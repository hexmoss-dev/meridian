use std::{fs, path::Path};

use super::in_order;

fn sources(folder: &Path, text: &mut String) {
    for entry in fs::read_dir(folder).expect("the sources can be listed") {
        let path = entry.expect("a source").path();
        if path.is_dir() {
            sources(&path, text);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            text.push_str(&fs::read_to_string(&path).expect("a source can be read"));
        }
    }
}

#[test]
fn the_search_knows_every_page_and_the_rows_on_it_are_there() {
    let mut text = String::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut text,
    );
    for entry in in_order() {
        let page = meridian_pages::page(entry.name)
            .unwrap_or_else(|| panic!("{} is not searched", entry.name));
        assert_eq!(page.title, entry.title, "{}", entry.name);
        for row in page.rows {
            for word in [row.title, row.key] {
                assert!(
                    text.contains(&format!("\"{word}\"")),
                    "{} has no {word}",
                    entry.name
                );
            }
        }
    }
}

fn test_settings(
    sender: super::Sender<super::Message>,
    availability: super::Availability,
) -> super::Settings {
    let mut settings = super::Settings::without_watchers(sender, None, availability);
    settings.show(0);
    settings
}

#[test]
fn network_pages_share_one_network_manager_watcher() {
    let mut app = meridian_toolkit::testing::AppDriver::new(|sender| {
        test_settings(sender, super::Availability::all())
    });
    app.send(super::Message::Show("wifi".to_owned()));
    let first = app.with(|settings| {
        settings
            .nm
            .as_ref()
            .map(std::rc::Rc::clone)
            .expect("wifi page initializes shared Nm")
    });
    app.send(super::Message::Show("network".to_owned()));
    app.send(super::Message::Show(super::mobile_network::NAME.to_owned()));
    let after = app.with(|settings| {
        settings
            .nm
            .as_ref()
            .map(std::rc::Rc::clone)
            .expect("shared Nm remains initialized")
    });
    assert!(std::rc::Rc::ptr_eq(&first, &after));
    drop(after);
    assert_eq!(
        std::rc::Rc::strong_count(&first),
        5,
        "Settings + 3 network pages + test handle share one Nm"
    );
}

#[test]
fn needing_text_answer_is_disabled_when_empty_or_whitespace() {
    let cancel = super::Reply::close("Cancel");
    let submit = super::Reply::with_text("Save", meridian_toolkit::Answer::Suggested, |_| {
        super::Message::Refresh
    });
    let plain = super::Asked::new("Name", "", vec![]);
    let mut secret = super::Asked::new("Password", "", vec![]);
    secret.secret = true;

    assert!(!super::asked_has_text(&plain, None, ""));
    assert!(!super::asked_has_text(&plain, Some("   "), ""));
    assert!(super::asked_has_text(&plain, Some("ada"), ""));

    assert!(!super::asked_has_text(&secret, Some("ignored"), ""));
    assert!(super::asked_has_text(&secret, Some("ignored"), "  "));
    assert!(super::asked_has_text(&secret, None, "s3cr3t"));

    assert!(super::asked_answer_enabled(&cancel, false));
    assert!(!super::asked_answer_enabled(&submit, false));
    assert!(super::asked_answer_enabled(&submit, true));
}

#[test]
fn answer_question_accepts_spaces_only_secret_and_rejects_spaces_only_plain() {
    use std::{cell::RefCell, rc::Rc};

    let answered = Rc::new(RefCell::new(Vec::<String>::new()));
    let captured = Rc::clone(&answered);
    let mut app = meridian_toolkit::testing::AppDriver::new(|sender| {
        test_settings(sender, super::Availability::all())
    });

    // Spaces-only password must submit intact.
    let mut secret_asked = super::Asked::new(
        "Password",
        "",
        vec![super::Reply::with_text(
            "Unlock",
            meridian_toolkit::Answer::Suggested,
            move |text| {
                captured.borrow_mut().push(text.to_owned());
                super::Message::Refresh
            },
        )],
    );
    secret_asked.secret = true;
    app.send(super::Message::Ask(Rc::new(secret_asked)));
    app.send(super::Message::AskedSecret(meridian_toolkit::Secret::from(
        "   ",
    )));
    app.send(super::Message::Answer(0));
    assert_eq!(answered.borrow().as_slice(), &["   "]);

    // Spaces-only non-secret input must still be rejected.
    let captured = Rc::clone(&answered);
    let plain_asked = super::Asked::new(
        "Name",
        "",
        vec![super::Reply::with_text(
            "Save",
            meridian_toolkit::Answer::Suggested,
            move |text| {
                captured.borrow_mut().push(text.to_owned());
                super::Message::Refresh
            },
        )],
    );
    app.send(super::Message::Ask(Rc::new(plain_asked)));
    app.send(super::Message::Draft(
        super::ASKED_FIELD.to_owned(),
        "   ".to_owned(),
    ));
    app.send(super::Message::Answer(0));
    assert_eq!(answered.borrow().as_slice(), &["   "]);
}

#[test]
fn sidebar_pick_does_not_scroll_while_external_show_reveals_sidebar() {
    use std::{cell::Cell, rc::Rc};

    use meridian_toolkit::{App, Body, Context, Page, View, Widget, empty};

    struct SidebarHarness {
        settings: super::Settings,
        scrolled: Rc<Cell<f32>>,
    }

    impl App for SidebarHarness {
        type Message = super::Message;

        fn update(&mut self, message: Self::Message) {
            self.settings.update(message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            let scrolled = Rc::clone(&self.scrolled);
            let list: View<super::Message> = self
                .settings
                .pages_list()
                .on_scrolled(move |offset| {
                    scrolled.set(offset);
                    super::Message::Refresh
                })
                .key("pages")
                .into();
            Body::sidebar(list, Page::new(empty()))
        }
    }

    let scrolled = Rc::new(Cell::new(0.0));
    let scrolled_in_harness = Rc::clone(&scrolled);
    let mut app =
        meridian_toolkit::testing::AppDriver::with_size(800.0, 240.0, |sender| SidebarHarness {
            settings: super::Settings {
                pages: in_order().map(|_| None).collect(),
                nm: None,
                preload: super::Preload::inert(),
                sender,
                shown: 0,
                subpage: super::SubpageStack::default(),
                ui: super::Ui::default(),
                asked: None,
                asked_secret: super::Secret::default(),
                toast: None,
                toasts: 0,
                live_sliders: crate::config::LiveSliders::default(),
                live_flush: None,
                search: String::new(),
                search_focused: false,
                narrow: Cell::new(false),
                narrow_sidebar_open: Cell::new(false),
                availability: super::Availability::all(),
            },
            scrolled: scrolled_in_harness,
        });

    let about_at = in_order()
        .position(|entry| entry.name == "about")
        .expect("about page exists");

    // Direct sidebar click switches pages without scrolling the sidebar.
    app.resize(800.0, 0.0);
    app.press_key(("sidebar", "about"));
    app.resize(800.0, 240.0);
    assert_eq!(app.with(|harness| harness.settings.shown), about_at);
    assert!(
        scrolled.get().abs() < f32::EPSILON,
        "direct sidebar click scrolled sidebar to {}",
        scrolled.get()
    );

    // External Show switches pages and reveals the active sidebar row.
    app.resize(800.0, 0.0);
    app.send(super::Message::Show("about".to_owned()));
    app.resize(800.0, 240.0);
    assert_eq!(app.with(|harness| harness.settings.shown), about_at);
    assert!(
        scrolled.get() > 0.0,
        "external Message::Show did not scroll sidebar to about (offset {})",
        scrolled.get()
    );
}

#[test]
fn unchanged_sound_levels_and_inactive_page_updates_skip_redraws() {
    use meridian_toolkit::App;

    let driver = meridian_toolkit::testing::AppDriver::new(|sender| super::Settings {
        pages: in_order().map(|_| None).collect(),
        nm: None,
        preload: super::Preload::inert(),
        sender,
        shown: 0,
        subpage: super::SubpageStack::default(),
        ui: super::Ui::default(),
        asked: None,
        asked_secret: super::Secret::default(),
        toast: None,
        toasts: 0,
        live_sliders: crate::config::LiveSliders::default(),
        live_flush: None,
        search: String::new(),
        search_focused: false,
        narrow: std::cell::Cell::new(false),
        narrow_sidebar_open: std::cell::Cell::new(false),
        availability: super::Availability::all(),
    });
    let mut settings = super::Settings {
        pages: in_order().map(|_| None).collect(),
        nm: None,
        preload: super::Preload::inert(),
        sender: driver.sender(),
        shown: 0,
        subpage: super::SubpageStack::default(),
        ui: super::Ui::default(),
        asked: None,
        asked_secret: super::Secret::default(),
        toast: None,
        toasts: 0,
        live_sliders: crate::config::LiveSliders::default(),
        live_flush: None,
        search: String::new(),
        search_focused: false,
        narrow: std::cell::Cell::new(false),
        narrow_sidebar_open: std::cell::Cell::new(false),
        availability: super::Availability::all(),
    };

    assert!(settings.update_changed(super::Message::Pick("sound".to_owned())));
    assert!(
        !settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
            0.0, 0.0
        )))
    );
    assert!(
        settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
            0.4, 0.0
        )))
    );
    assert!(
        !settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
            0.4, 0.0
        )))
    );
    assert!(
        settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
            0.0, 0.0
        )))
    );
    assert!(
        !settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
            0.0, 0.0
        )))
    );

    // Background updates for inactive pages do not schedule a redraw.
    assert!(
        !settings.update_changed(super::Message::Power(super::power::Message::OnBattery(
            true
        )))
    );
    assert!(!settings.update_changed(super::Message::Power(super::power::Message::Battery(None))));
    assert!(!settings.update_changed(super::Message::Bluetooth(
        super::bluetooth::Message::CloseDetails
    )));

    assert!(settings.update_changed(super::Message::Pick("about".to_owned())));
    assert!(
        !settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
            0.75, 0.25
        )))
    );
    assert!(!settings.update_changed(super::Message::Power(super::power::Message::Battery(None))));
}

#[test]
fn sidebar_search_is_always_visible_filters_clears_and_reveals_results() {
    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        test_settings(sender, super::Availability::all())
    });
    assert!(!app.with(|settings| settings.search_focused));
    assert!(app.shows("About"));

    // Search field is mounted on initial open without pressing Ctrl+F.
    app.type_into_key(super::SEARCH_FIELD, "density");
    assert_eq!(app.with(|settings| settings.search.clone()), "density");
    assert!(app.shows("Appearance"));
    assert!(!app.shows("About"));

    // Picking a matched row switches to its page.
    app.press_key(("appearance", "density"));
    let appearance_at = in_order()
        .position(|entry| entry.name == "appearance")
        .expect("appearance entry");
    assert_eq!(app.with(|settings| settings.shown), appearance_at);

    // Clicking the inline clear button resets search and restores all pages.
    app.press_key("clear");
    assert!(app.with(|settings| settings.search.is_empty()));
    assert!(app.shows("About"));
}

#[test]
fn keyboard_search_focuses_appends_and_clears_on_escape_respecting_modals() {
    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        test_settings(sender, super::Availability::all())
    });

    // Typing a printable character on a page appends to search and focuses the field.
    app.shortcut("z");
    assert!(app.with(|settings| settings.search == "z" && settings.search_focused));

    // Escape while focused clears search cleanly.
    app.shortcut("Escape");
    assert!(app.with(|settings| settings.search.is_empty()));

    // Ctrl+F focuses the always-visible sidebar search field.
    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        test_settings(sender, super::Availability::all())
    });
    app.shortcut("<Control>f");
    assert!(app.with(|settings| settings.search_focused));
    app.type_into_key(super::SEARCH_FIELD, "wifi");
    assert!(app.shows("Wi-Fi"));
    assert!(!app.shows("About"));

    // Escape dismisses an open Asked modal before clearing non-empty search.
    app.send(super::Message::Ask(std::rc::Rc::new(super::Asked::new(
        "Confirm",
        "Proceed?",
        vec![super::Reply::close("Cancel")],
    ))));
    app.send(super::Message::Escape);
    assert!(app.with(|settings| settings.asked.is_none() && settings.search == "wifi"));

    // Escape with no dialog open clears non-empty search and restores the page list.
    app.send(super::Message::Escape);
    assert!(app.with(|settings| settings.search.is_empty()));
    assert!(app.shows("About"));
}

#[test]
fn narrow_search_opens_sidebar_drawer_focuses_field_and_clears_on_dismiss() {
    let mut app = meridian_toolkit::testing::AppDriver::with_size(480.0, 600.0, |sender| {
        test_settings(sender, super::Availability::all())
    });
    assert!(!app.with(|settings| settings.narrow_sidebar_open.get()));

    app.shortcut("<Control>f");
    assert!(app.with(|settings| settings.narrow_sidebar_open.get()));
    assert!(
        app.with(|settings| settings.search_focused),
        "Ctrl+F in narrow mode must open the sidebar drawer and focus the search field"
    );

    // Clicking clear inside the narrow drawer clears text without dismissing the drawer.
    app.type_into_key(super::SEARCH_FIELD, "appearance");
    app.press_key("clear");
    assert!(
        app.with(|settings| { settings.narrow_sidebar_open.get() && settings.search.is_empty() })
    );

    // Closing the narrow drawer clears any active search query.
    app.send(super::Message::Search("appearance".to_owned()));
    app.send(super::Message::ToggleNarrowSidebar);
    assert!(
        app.with(|settings| { !settings.narrow_sidebar_open.get() && settings.search.is_empty() })
    );

    // Typing printable text re-opens the drawer, appends, and focuses the search field.
    app.send(super::Message::TypedSearch("d".to_owned()));
    assert!(app.with(|settings| {
        settings.narrow_sidebar_open.get() && settings.search == "d" && settings.search_focused
    }));
}

#[test]
fn wide_search_does_not_leave_narrow_sidebar_open_after_resize() {
    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        test_settings(sender, super::Availability::all())
    });
    assert!(!app.with(|settings| settings.narrow.get()));
    assert!(!app.with(|settings| settings.narrow_sidebar_open.get()));

    app.shortcut("<Control>f");
    assert!(app.with(|settings| settings.search_focused && !settings.narrow_sidebar_open.get()));

    app.send(super::Message::Search("wifi".to_owned()));
    app.send(super::Message::Escape);
    assert!(app.with(|settings| settings.search.is_empty() && !settings.narrow_sidebar_open.get()));

    app.resize(480.0, 600.0);
    assert!(app.with(|settings| settings.narrow.get() && !settings.narrow_sidebar_open.get()));

    // Opening the narrow sidebar then resizing wide resets narrow_sidebar_open.
    app.shortcut("<Control>f");
    assert!(app.with(|settings| settings.narrow_sidebar_open.get()));
    app.resize(1200.0, 900.0);
    assert!(app.with(|settings| !settings.narrow.get() && !settings.narrow_sidebar_open.get()));
    app.resize(480.0, 600.0);
    assert!(app.with(|settings| settings.narrow.get() && !settings.narrow_sidebar_open.get()));
}

#[test]
fn unavailable_wifi_deep_link_does_not_instantiate_page_or_start_nm() {
    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        test_settings(sender, super::Availability::none())
    });
    app.send(super::Message::Show("wifi".to_owned()));

    let wifi_at = in_order()
        .position(|entry| entry.name == "wifi")
        .expect("wifi entry");
    assert!(app.shows("Wi-Fi Is Not Available"));
    assert!(app.with(|settings| settings.nm.is_none()));
    assert!(app.with(|settings| settings.pages[wifi_at].is_none()));

    app.send(super::Message::Availability(super::Availability::all()));
    assert!(app.with(|settings| settings.nm.is_some()));
    assert!(app.with(|settings| settings.pages[wifi_at].is_some()));
}

#[test]
fn uninstalled_optional_pages_hide_from_sidebar_and_search_and_show_empty_state_on_deep_link() {
    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        test_settings(sender, super::Availability::none())
    });

    // Optional pages are omitted from the sidebar when uninstalled, while
    // Connectivity stays visible and hides only its Streaming subpage.
    assert!(app.shows("Connectivity"));
    assert!(!app.shows("Streaming"));
    assert!(!app.shows("Bluetooth"));
    assert!(!app.shows("Wi-Fi"));
    assert!(app.shows("Displays"));

    // Connectivity landing hides only Streaming while keeping File Sharing, Clipboard, and Shelf.
    app.send(super::Message::Pick("connectivity".to_owned()));
    assert!(app.shows("File Sharing"));
    assert!(app.shows("Clipboard"));
    assert!(app.shows("Shelf"));
    assert!(!app.shows("Streaming"));

    // Settings search also excludes uninstalled pages and optional subpages.
    app.send(super::Message::StartSearch);
    app.send(super::Message::Search("streaming".to_owned()));
    assert!(app.shows("No Results"));
    app.send(super::Message::Search("bluetooth".to_owned()));
    assert!(app.shows("No Results"));
    app.send(super::Message::Search("wifi".to_owned()));
    assert!(app.shows("No Results"));
    app.send(super::Message::Search(String::new()));

    // Legacy `streaming` deep-link opens Connectivity -> Streaming with the
    // localized unavailable empty state and zero interactive controls.
    app.send(super::Message::Show("streaming".to_owned()));
    assert_eq!(
        app.with(|settings| (
            settings.active_page_name(),
            settings.subpage.active().map(str::to_owned),
        )),
        (Some("connectivity"), Some("streaming".to_owned()))
    );
    assert!(app.shows("Streaming Is Not Installed"));
    assert!(!app.shows("Allow Connections"));
    assert!(!app.shows("Ask Here Each Time"));
    assert!(!app.shows("Live Previews"));

    // Back button returns to the Connectivity landing page.
    app.press_key("back");
    assert_eq!(
        app.with(|settings| settings.subpage.active().map(str::to_owned)),
        None
    );
    assert!(app.shows("File Sharing"));

    app.send(super::Message::Show("bluetooth".to_owned()));
    assert!(app.shows("Bluetooth Is Not Available"));
    app.send(super::Message::Show("wifi".to_owned()));
    assert!(app.shows("Wi-Fi Is Not Available"));

    // Becoming available restores Bluetooth, Wi-Fi, and the Streaming subpage.
    app.send(super::Message::Availability(super::Availability::all()));
    app.send(super::Message::Pick("connectivity".to_owned()));
    assert!(app.shows("Streaming"));
    assert!(app.shows("Bluetooth"));
    assert!(app.shows("Wi-Fi"));
}

#[test]
fn initial_sidebar_matches_local_availability_without_post_open_shift() {
    let local = super::Availability::local();
    let initial_availability = std::rc::Rc::new(std::cell::Cell::new(None));
    let initial_listed = std::rc::Rc::new(std::cell::Cell::new((false, false, false)));
    let capture_availability = std::rc::Rc::clone(&initial_availability);
    let capture_listed = std::rc::Rc::clone(&initial_listed);
    let lists_by_name = |settings: &super::Settings, name: &str| {
        let place = in_order()
            .position(|entry| entry.name == name)
            .expect("optional entry exists");
        let entry = in_order().nth(place).expect("optional entry exists");
        settings.lists(entry, place)
    };
    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        let settings = super::Settings::new(sender, None);
        capture_availability.set(Some(settings.availability));
        capture_listed.set((
            lists_by_name(&settings, "connectivity"),
            lists_by_name(&settings, "bluetooth"),
            lists_by_name(&settings, "wifi"),
        ));
        settings
    });
    assert_eq!(
        initial_availability.get(),
        Some(local),
        "Settings::new must seed availability synchronously before first frame"
    );
    assert_eq!(
        initial_listed.get(),
        (true, local.bluetooth, local.wifi),
        "first-frame sidebar entries must match local availability before async probes settle"
    );
    let settled_texts = app.texts();
    assert!(app.shows("Connectivity"));
    assert_eq!(app.shows("Bluetooth"), local.bluetooth);
    assert_eq!(app.shows("Wi-Fi"), local.wifi);

    app.send(super::Message::Availability(local));
    assert_eq!(
        app.texts(),
        settled_texts,
        "sidebar labels must not shift when the matching availability probe arrives"
    );
}

#[test]
fn local_probe_populates_first_frame_sidebar_and_skips_redundant_redraw() {
    use meridian_toolkit::App;

    let full_probe = super::Probe {
        stream_binary: true,
        bluez_unit: true,
        bluetooth_adapter: true,
        nm_unit: true,
        wireless_interface: true,
        ..super::Probe::default()
    };
    let initial = std::rc::Rc::new(std::cell::Cell::new(None));
    let capture = std::rc::Rc::clone(&initial);
    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        let settings = super::Settings::with_local_probe(sender, None, &full_probe);
        capture.set(Some(settings.availability));
        settings
    });
    assert_eq!(initial.get(), Some(super::Availability::all()));

    let labels = app.texts();
    let pos = |text: &str| {
        labels
            .iter()
            .position(|shown| shown == text)
            .unwrap_or_else(|| panic!("{text} missing from initial sidebar"))
    };
    assert!(pos("Displays") < pos("Wi-Fi"));
    assert!(pos("Wi-Fi") < pos("Network"));
    assert!(pos("Network") < pos("Bluetooth"));
    assert!(pos("Bluetooth") < pos("Sound"));
    assert!(pos("Connectivity") < pos("Date & Time"));

    // Deep-linking opens directly instead of flashing an unavailable empty state.
    app.send(super::Message::Show("wifi".to_owned()));
    assert!(!app.shows("Wi-Fi Is Not Available"));
    let wifi_at = in_order()
        .position(|entry| entry.name == "wifi")
        .expect("wifi entry");
    assert!(app.with(|settings| settings.pages[wifi_at].is_some()));

    let mut direct = super::Settings::with_local_probe(app.sender(), None, &full_probe);
    assert!(!direct.update_changed(super::Message::Availability(super::Availability::all())));
}

#[test]
fn partial_local_probe_hides_missing_pages_and_skips_matching_redraw() {
    use meridian_toolkit::App;

    let wired_probe = super::Probe {
        stream_unit: true,
        bluez_bus_activatable: true,
        bluetooth_adapter: true,
        nm_unit: true,
        ..super::Probe::default()
    };
    let expected = super::Availability {
        streaming: true,
        bluetooth: true,
        wifi: false,
    };
    let app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        super::Settings::with_local_probe(sender, None, &wired_probe)
    });
    assert!(app.shows("Connectivity"));
    assert!(app.shows("Bluetooth"));
    assert!(!app.shows("Wi-Fi"));

    let mut direct = super::Settings::with_local_probe(app.sender(), None, &wired_probe);
    assert_eq!(direct.availability, expected);
    assert!(!direct.update_changed(super::Message::Availability(expected)));
}

#[test]
fn sliding_deduplicates_identical_values_and_live_slide_paces_commits() {
    use std::{cell::RefCell, rc::Rc};

    use meridian_toolkit::App;

    let app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        super::Settings::new(sender, None)
    });
    let mut settings = super::Settings::new(app.sender(), None);

    assert!(settings.update_changed(super::Message::Sliding("speed", Some(1.25))));
    assert!(!settings.update_changed(super::Message::Sliding("speed", Some(1.25))));
    assert!(settings.update_changed(super::Message::Sliding("speed", Some(1.5))));
    assert!(settings.update_changed(super::Message::Sliding("speed", None)));
    assert!(!settings.update_changed(super::Message::Sliding("speed", None)));

    let committed: Rc<RefCell<Vec<f64>>> = Rc::default();
    let log = Rc::clone(&committed);
    let commit: Rc<dyn Fn(f64)> = Rc::new(move |value| log.borrow_mut().push(value));

    assert!(settings.update_changed(super::Message::LiveSlide {
        key: "glass-clarity",
        share: 0.2,
        value: 0.2,
        held: true,
        commit: Rc::clone(&commit),
    }));
    assert_eq!(*committed.borrow(), vec![0.2]);

    // Duplicate held tick skips both view rebuild and commit.
    assert!(!settings.update_changed(super::Message::LiveSlide {
        key: "glass-clarity",
        share: 0.2,
        value: 0.2,
        held: true,
        commit: Rc::clone(&commit),
    }));
    assert_eq!(*committed.borrow(), vec![0.2]);

    // Release at a new value clears sliding state and flushes immediately.
    assert!(settings.update_changed(super::Message::LiveSlide {
        key: "glass-clarity",
        share: 0.8,
        value: 0.8,
        held: false,
        commit,
    }));
    assert_eq!(settings.ui.sliding("glass-clarity"), None);
    assert_eq!(*committed.borrow(), vec![0.2, 0.8]);
}

#[test]
fn preload_gates_optional_services_on_local_probe_and_availability() {
    let app = meridian_toolkit::testing::AppDriver::new(|sender| {
        super::Settings::with_local_probe(sender, None, &super::Probe::default())
    });
    assert!(app.with(|settings| {
        settings.nm.is_none()
            && !settings.preload.bluez_following()
            && !settings.preload.streaming_pending()
            && settings.preload.streaming().is_none()
    }));

    let full_probe = super::Probe {
        stream_binary: true,
        bluez_unit: true,
        bluetooth_adapter: true,
        nm_unit: true,
        wireless_interface: true,
        ..super::Probe::default()
    };
    let full = meridian_toolkit::testing::AppDriver::new(|sender| {
        super::Settings::with_local_probe(sender, None, &full_probe)
    });
    assert!(full.with(|settings| {
        settings.nm.is_some()
            && settings.preload.bluez_following()
            && (settings.preload.streaming_pending() || settings.preload.streaming().is_some())
    }));
}

fn test_sound_properties(output_label: &str) -> crate::bus::Properties {
    use crate::bus::{Properties, owned};

    let mut audio = Properties::new();
    audio.insert("Available".to_owned(), owned(true));
    audio.insert(
        "Outputs".to_owned(),
        owned(vec![("out".to_owned(), output_label.to_owned())]),
    );
    audio.insert("DefaultOutput".to_owned(), owned("out"));
    audio.insert("Volume".to_owned(), owned(0.5_f64));
    audio.insert("Muted".to_owned(), owned(false));
    audio
}

#[test]
fn live_sound_and_power_updates_refresh_preloaded_snapshots_before_first_open() {
    use std::rc::Rc;

    use crate::{power, sound};

    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        test_settings(sender, super::Availability::all())
    });

    app.send(super::Message::Preload(super::PreloadMessage::Sound(
        sound::Message::Ready(Rc::new(sound::Initial {
            owner: Some(":1.10".to_owned()),
            audio: test_sound_properties("Desk Speakers"),
            themes: Vec::new(),
        })),
    )));
    app.send(super::Message::Preload(super::PreloadMessage::Sound(
        sound::Message::Audio(test_sound_properties("Studio Headphones")),
    )));
    app.send(super::Message::Preload(super::PreloadMessage::Sound(
        sound::Message::Owner(Some(":1.11".to_owned())),
    )));

    app.send(super::Message::Preload(super::PreloadMessage::Power(
        power::Message::Snapshot(Rc::new(power::Snapshot {
            offered: vec!["balanced".to_owned()],
            active: Some("balanced".to_owned()),
            battery: Some(power::Charge::for_test(50.0, 2)),
            on_battery: true,
            device: None,
            history: None,
            has_lid: false,
            profiles_watched: true,
            upower_watched: true,
        })),
    )));
    app.send(super::Message::Preload(super::PreloadMessage::Power(
        power::Message::Modes {
            offered: vec!["performance".to_owned(), "balanced".to_owned()],
            active: Some("performance".to_owned()),
        },
    )));
    app.send(super::Message::Preload(super::PreloadMessage::Power(
        power::Message::Battery(Some(power::Charge::for_test(88.0, 1))),
    )));
    app.send(super::Message::Preload(super::PreloadMessage::Power(
        power::Message::OnBattery(false),
    )));

    app.send(super::Message::Pick("sound".to_owned()));
    assert!(app.shows("Studio Headphones"));
    assert!(!app.shows("Desk Speakers"));

    app.send(super::Message::Pick("power".to_owned()));
    assert!(app.shows("Performance"));
    assert!(app.shows("88% · Charging"));
}

#[test]
fn live_privacy_updates_refresh_preloaded_snapshot_before_first_open() {
    use std::rc::Rc;

    use crate::{
        passwords::{Keyring, Read},
        privacy,
    };

    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        test_settings(sender, super::Availability::all())
    });

    app.send(super::Message::Preload(super::PreloadMessage::Privacy(
        privacy::Message::Loaded(Rc::new(privacy::Initial {
            store: None,
            remembered: Rc::from([]),
            remembered_loaded: true,
            passwords: None,
            keyrings: Rc::default(),
            keyrings_loaded: true,
        })),
    )));
    app.send(super::Message::Preload(super::PreloadMessage::Privacy(
        privacy::Message::Remembered(Rc::from([privacy::Granted::for_test("Screen Recorder")])),
    )));
    app.send(super::Message::Preload(super::PreloadMessage::Privacy(
        privacy::Message::Keyrings(Rc::new(Read {
            keyrings: vec![Keyring {
                path: "/org/freedesktop/secrets/collection/login".to_owned(),
                label: "Login".to_owned(),
                locked: true,
            }],
            saved: None,
            login_locked: Some(true),
            keys: Vec::new(),
        })),
    )));

    app.send(super::Message::Pick("privacy".to_owned()));
    assert!(app.shows("1 permission"));
    assert!(app.shows("Locked"));

    app.press_key("remembered-link");
    assert!(app.shows("Screen Recorder"));
    app.press_key("back");
    app.press_key("keyrings-link");
    assert!(app.shows("Login"));
}

#[test]
fn date_time_clock_stops_ticking_when_window_suspended() {
    use std::time::{Duration, Instant};

    use meridian_toolkit::{App, Body, Context, Subscription, WindowState, testing::AppDriver};

    struct TickHarness {
        settings: super::Settings,
        ticks: usize,
    }

    impl App for TickHarness {
        type Message = super::Message;

        fn update_changed(&mut self, message: Self::Message) -> bool {
            if matches!(
                message,
                super::Message::DateTime(super::date_time::Message::Tick)
            ) {
                self.ticks += 1;
            }
            self.settings.update_changed(message)
        }

        fn update(&mut self, message: Self::Message) {
            if matches!(
                message,
                super::Message::DateTime(super::date_time::Message::Tick)
            ) {
                self.ticks += 1;
            }
            self.settings.update(message);
        }

        fn body(&self, cx: &Context) -> Body<Self::Message> {
            self.settings.body(cx)
        }

        fn subscriptions(&self, cx: &Context) -> Vec<Subscription<Self::Message>> {
            self.settings.subscriptions(cx)
        }
    }

    let mut app = AppDriver::with_size(1200.0, 900.0, |sender| TickHarness {
        settings: test_settings(sender, super::Availability::all()),
        ticks: 0,
    });
    app.send(super::Message::Pick("date-time".to_owned()));
    app.run_until("date-time clock ticks while active", |driver| {
        driver.with(|harness| harness.ticks >= 1)
    });

    app.set_window_state(WindowState::default().active(false).suspended(true));
    let paused_ticks = app.with(|harness| harness.ticks);
    let until = Instant::now() + Duration::from_millis(1200);
    while Instant::now() < until {
        app.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        app.with(|harness| harness.ticks),
        paused_ticks,
        "date-time clock must not tick while the window is suspended"
    );

    app.set_window_state(WindowState::default().active(true).suspended(false));
    app.run_until("date-time clock resumes after unsuspend", |driver| {
        driver.with(|harness| harness.ticks > paused_ticks)
    });

    app.send(super::Message::Pick("about".to_owned()));
    let inactive_ticks = app.with(|harness| harness.ticks);
    let until = Instant::now() + Duration::from_millis(1200);
    while Instant::now() < until {
        app.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        app.with(|harness| harness.ticks),
        inactive_ticks,
        "date-time clock must not tick after leaving date-time"
    );
}

#[test]
fn narrow_navigation_closes_sidebar_drawer_and_clears_search() {
    let mut app = meridian_toolkit::testing::AppDriver::with_size(480.0, 600.0, |sender| {
        test_settings(sender, super::Availability::all())
    });
    assert!(app.with(|settings| settings.narrow.get()));

    app.send(super::Message::ToggleNarrowSidebar);
    app.send(super::Message::Search("appearance".to_owned()));
    assert!(app.with(|settings| settings.narrow_sidebar_open.get()));

    app.send(super::Message::Pick("appearance".to_owned()));
    assert!(
        app.with(|settings| !settings.narrow_sidebar_open.get() && settings.search.is_empty()),
        "Pick in narrow mode must close the sidebar drawer and clear search"
    );

    app.send(super::Message::ToggleNarrowSidebar);
    app.send(super::Message::Search("night".to_owned()));
    app.send(super::Message::Found("displays", None, Some("night-light")));
    assert!(
        app.with(|settings| !settings.narrow_sidebar_open.get() && settings.search.is_empty()),
        "Found in narrow mode must close the sidebar drawer and clear search"
    );
}

#[test]
fn subpage_stack_enforces_two_levels_and_resets_on_sidebar_switch() {
    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        test_settings(sender, super::Availability::all())
    });

    app.send(super::Message::Pick("appearance".to_owned()));
    assert_eq!(app.with(|s| s.subpage.depth()), 0);
    assert!(app.shows("Glass"));
    assert!(app.shows("Window Borders"));
    assert!(!app.shows("App Glass"));

    // Clicking a subpage row pushes level 2 with back button and subpage title.
    app.press_key("glass-link");
    assert_eq!(app.with(|s| s.subpage.depth()), 1);
    assert_eq!(
        app.with(|s| s.subpage.active().map(str::to_owned)),
        Some("glass".to_owned())
    );
    assert!(app.shows("App Glass"));

    // Pushing another subpage replaces level 2 instead of nesting a 3rd level.
    app.send(super::Message::PushSubpage("animations".to_owned()));
    assert_eq!(app.with(|s| s.subpage.depth()), 1);
    assert_eq!(
        app.with(|s| s.subpage.active().map(str::to_owned)),
        Some("animations".to_owned())
    );
    assert!(app.shows("Minimize Effect"));

    // Back button pops cleanly to the landing page.
    app.press_key("back");
    assert_eq!(app.with(|s| s.subpage.depth()), 0);
    assert!(app.shows("Density"));

    // Switching sidebar items resets any pushed subpage.
    app.press_key("window-controls-link");
    assert_eq!(app.with(|s| s.subpage.depth()), 1);
    app.send(super::Message::Pick("power".to_owned()));
    assert_eq!(app.with(|s| s.subpage.depth()), 0);
    assert!(app.shows("Screen & Sleep"));
    assert!(app.shows("Power Buttons & Lid"));

    // Re-picking the active sidebar item while in a subpage returns to its landing page.
    app.press_key("screen-sleep-link");
    assert_eq!(app.with(|s| s.subpage.depth()), 1);
    assert!(app.shows("Blank Screen Delay"));
    app.send(super::Message::Pick("power".to_owned()));
    assert_eq!(app.with(|s| s.subpage.depth()), 0);
    assert!(app.shows("Screen & Sleep"));
}

#[test]
fn search_and_legacy_cli_aliases_deep_link_into_target_subpages() {
    let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
        test_settings(sender, super::Availability::all())
    });

    // Settings search finds a row inside a level-2 subpage and jumps straight to it.
    app.type_into_key(super::SEARCH_FIELD, "app glass");
    app.press_key(("appearance", "glass-apps"));
    assert_eq!(
        app.with(|s| (s.active_page_name(), s.subpage.active().map(str::to_owned))),
        (Some("appearance"), Some("glass".to_owned()))
    );
    assert!(app.shows("App Glass"));

    // Search matches a subpage directly (e.g. "streaming" under Connectivity).
    app.press_key("clear");
    app.type_into_key(super::SEARCH_FIELD, "streaming");
    app.press_key(("connectivity", "subpage", "streaming"));
    assert_eq!(
        app.with(|s| (s.active_page_name(), s.subpage.active().map(str::to_owned))),
        (Some("connectivity"), Some("streaming".to_owned()))
    );
    assert!(app.shows("Allow Connections"));

    // Legacy CLI alias `passwords` opens Privacy & Security -> Keyrings & Passwords.
    app.send(super::Message::Show("passwords".to_owned()));
    assert_eq!(
        app.with(|s| (s.active_page_name(), s.subpage.active().map(str::to_owned))),
        (Some("privacy"), Some("keyrings".to_owned()))
    );
    assert!(app.shows("Keyrings & Passwords"));

    // Legacy CLI alias `streaming` opens Connectivity -> Streaming.
    app.send(super::Message::Show("streaming".to_owned()));
    assert_eq!(
        app.with(|s| (s.active_page_name(), s.subpage.active().map(str::to_owned))),
        (Some("connectivity"), Some("streaming".to_owned()))
    );
    assert!(app.shows("Connect to This Computer"));
}
