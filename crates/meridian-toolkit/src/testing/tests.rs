use std::rc::Rc;

use super::{AppDriver, Driver};
use crate::{
    App, Body, Context, Page, Steps, View, Widget, WidgetAccess, WidgetInput, WidgetLayout, button,
    empty, entry, label,
    sender::Sender,
    slider, spin_row,
    surface::{Component, Surface, WindowOptions, window},
    view::{Axis, lazy_list, scroll},
};

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    PlacedReturned,
    PlacedSent(f32),
    SizedSent(f32, f32),
    LeftOutSent(Vec<usize>),
}

struct LayoutSender {
    sender: Sender<Msg>,
    received: Vec<Msg>,
}

impl Component for LayoutSender {
    type Message = Msg;

    fn update(&mut self, message: Msg) {
        self.received.push(message);
    }

    fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
        let placed_sender = self.sender.clone();
        let sized_sender = self.sender.clone();
        let left_out_sender = self.sender.clone();
        let mut content: View<Msg> = crate::row![
            empty::<Msg>().min_size(100.0, 20.0),
            empty::<Msg>().min_size(100.0, 20.0).overflow_priority(1),
        ]
        .leave_out_overflow()
        .on_placed(|_| Msg::PlacedReturned)
        .into();
        content =
            content.on_placed_run(move |place| placed_sender.send(Msg::PlacedSent(place.width)));
        content.run_mut().sized = Some(Rc::new(move |width, height| {
            sized_sender.send(Msg::SizedSent(width, height));
        }));
        content.run_mut().left_out = Some(Rc::new(move |left| {
            left_out_sender.send(Msg::LeftOutSent(left));
        }));
        vec![window(
            "main",
            WindowOptions::default().size(120, 40),
            content,
        )]
    }
}

#[test]
fn layout_callbacks_can_send_messages_during_describe() {
    let driver = Driver::new(|sender| LayoutSender {
        sender,
        received: Vec::new(),
    });
    driver.with(|component| {
        assert!(component.received.contains(&Msg::PlacedReturned));
        assert!(component.received.contains(&Msg::PlacedSent(120.0)));
        assert!(component.received.contains(&Msg::SizedSent(120.0, 40.0)));
        assert!(component.received.contains(&Msg::LeftOutSent(vec![1])));
    });
}

#[derive(Clone, Debug, PartialEq)]
enum RichMsg {
    Delete(usize),
    Volume(f32),
    Copies(f64),
    Saved,
    FirstText(String),
    SecondText(String),
    Scrolled(f32),
}

struct RichApp {
    deleted: Vec<usize>,
    volume: f32,
    copies: f64,
    saves: usize,
    first_text: String,
    second_text: String,
    last_scroll: f32,
}

impl Default for RichApp {
    fn default() -> Self {
        Self {
            deleted: Vec::new(),
            volume: 0.5,
            copies: 2.0,
            saves: 0,
            first_text: String::new(),
            second_text: String::new(),
            last_scroll: 0.0,
        }
    }
}

impl App for RichApp {
    type Message = RichMsg;

    fn update(&mut self, message: RichMsg) {
        match message {
            RichMsg::Delete(idx) => self.deleted.push(idx),
            RichMsg::Volume(v) => self.volume = v,
            RichMsg::Copies(v) => self.copies = v,
            RichMsg::Saved => self.saves += 1,
            RichMsg::FirstText(text) => self.first_text = text,
            RichMsg::SecondText(text) => self.second_text = text,
            RichMsg::Scrolled(at) => self.last_scroll = at,
        }
    }

    fn body(&self, _: &Context) -> Body<RichMsg> {
        let content = crate::col![
            button("Delete").on_press(RichMsg::Delete(0)).key("del-0"),
            button("Delete").on_press(RichMsg::Delete(1)).key("del-1"),
            slider(self.volume, |value, _| RichMsg::Volume(value)).accessible_name("Volume"),
            spin_row(
                "Copies",
                self.copies,
                Steps::new(1.0, 10.0, 1.0),
                RichMsg::Copies,
            ),
            entry(&self.first_text)
                .placeholder("Note")
                .on_input(RichMsg::FirstText)
                .autofocus()
                .key("note-0"),
            entry(&self.second_text)
                .placeholder("Note")
                .on_input(RichMsg::SecondText)
                .key("note-1"),
            scroll(
                Axis::Down,
                lazy_list(60, 40.0, |at| {
                    label(format!("Row {at}")).min_height(40.0).key(at)
                }),
            )
            .min_height(120.0)
            .on_scrolled(RichMsg::Scrolled),
        ]
        .shortcut("<Control>s", RichMsg::Saved);
        Body::page(Page::new(content).title("Rich"))
    }
}

#[test]
fn driver_supports_with_size_disambiguation_numeric_focus_shortcut_and_scroll() {
    let mut driver = AppDriver::with_size(640.0, 480.0, |_| RichApp::default());
    assert_eq!(driver.focused().as_deref(), Some("Note"));

    driver.press_nth("Delete", 1);
    driver.press_key("del-0");
    assert_eq!(driver.with(|app| app.deleted.clone()), vec![1, 0]);

    driver.type_into_nth("Note", 1, "second");
    driver.type_into_key("note-0", "first");
    assert_eq!(driver.with(|app| app.first_text.clone()), "first");
    assert_eq!(driver.with(|app| app.second_text.clone()), "second");

    driver.set_value("Volume", 75.0);
    assert_eq!(driver.numeric_value_of("Volume"), Some(75.0));
    driver.increment("Volume");
    assert!((driver.with(|app| app.volume) - 0.80).abs() < 1e-4);
    driver.decrement("Copies");
    assert!((driver.with(|app| app.copies) - 1.0).abs() < 1e-4);

    driver.focus("Volume");
    assert_eq!(driver.focused().as_deref(), Some("Volume"));

    driver.shortcut("<Control>s");
    assert_eq!(driver.with(|app| app.saves), 1);

    driver.scroll(200.0);
    assert!(driver.with(|app| app.last_scroll) >= 199.0);
    driver.scroll_in("Row 5", 100.0);
    assert!(driver.with(|app| app.last_scroll) >= 299.0);
}

#[test]
fn only_and_drop_diagnostics_name_caller_and_candidates() {
    let mut driver = AppDriver::new(|_| RichApp::default());

    let missing = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        driver.type_into("MissingField", "abc");
    }))
    .expect_err("missing field must panic");
    let missing_msg = missing.downcast_ref::<String>().map_or("", String::as_str);
    assert!(missing_msg.contains("type_into:"), "got: {missing_msg}");
    assert!(missing_msg.contains("visible views:"), "got: {missing_msg}");

    let dup = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        driver.press("Delete");
    }))
    .expect_err("duplicate button must panic");
    let dup_msg = dup.downcast_ref::<String>().map_or("", String::as_str);
    assert!(dup_msg.contains("press: 2 views"), "got: {dup_msg}");
    assert!(dup_msg.contains("press_nth"), "got: {dup_msg}");

    let unhandled_drop = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        driver.drop_files("Volume", &["file:///tmp/x"]);
    }))
    .expect_err("unhandled drop must panic");
    let drop_msg = unhandled_drop
        .downcast_ref::<String>()
        .map_or("", String::as_str);
    assert!(
        drop_msg.contains("drop_files:") && drop_msg.contains("no drop handler"),
        "got: {drop_msg}"
    );
}

#[test]
fn settle_drains_commands_when_update_changed_returns_false() {
    #[derive(Clone)]
    enum Msg {
        FocusSecond,
        CopyText,
        OpenUri,
    }

    struct SilentCommands {
        sender: Sender<Msg>,
    }

    impl App for SilentCommands {
        type Message = Msg;

        fn update(&mut self, _: Msg) {}

        fn update_changed(&mut self, message: Msg) -> bool {
            match message {
                Msg::FocusSecond => self.sender.focus("second"),
                Msg::CopyText => self.sender.copy_text("copied"),
                Msg::OpenUri => self.sender.open("https://example.invalid"),
            }
            false
        }

        fn body(&self, _: &Context) -> Body<Msg> {
            Body::page(Page::new(crate::col![
                button("First").on_press(Msg::FocusSecond).key("first"),
                button("Second").on_press(Msg::CopyText).key("second"),
                button("Open").on_press(Msg::OpenUri).key("open"),
            ]))
        }
    }

    let mut driver = AppDriver::new(|sender| SilentCommands { sender });
    driver.press("First");
    assert_eq!(
        driver.focused().as_deref(),
        Some("Second"),
        "focus command must be drained even when update_changed returns false"
    );
    driver.press("Second");
    assert_eq!(
        driver.clipboard_text(),
        Some("copied"),
        "copy_text command must be drained even when update_changed returns false"
    );
    driver.press("Open");
    assert_eq!(
        driver.opened(),
        ["https://example.invalid"],
        "open command must be drained even when update_changed returns false"
    );
}

#[test]
fn driver_reports_and_activates_tri_state_checkboxes() {
    use crate::{CheckState, Role, check_state, list_row};

    #[derive(Clone)]
    enum Msg {
        ToggleFolder,
        ToggleFirst,
    }

    struct FileSelection {
        items: [bool; 2],
    }

    impl FileSelection {
        fn folder_state(&self) -> CheckState {
            match self.items {
                [false, false] => CheckState::Unchecked,
                [true, true] => CheckState::Checked,
                _ => CheckState::Mixed,
            }
        }
    }

    impl App for FileSelection {
        type Message = Msg;

        fn update(&mut self, message: Msg) {
            match message {
                Msg::ToggleFolder => {
                    let next = self.folder_state() != CheckState::Checked;
                    self.items = [next, next];
                }
                Msg::ToggleFirst => self.items[0] = !self.items[0],
            }
        }

        fn body(&self, _: &Context) -> Body<Msg> {
            Body::page(Page::new(crate::col![
                list_row("Archive")
                    .prefix(check_state(self.folder_state()))
                    .on_press(Msg::ToggleFolder),
                list_row("Track 1")
                    .prefix(crate::check(self.items[0]))
                    .on_press(Msg::ToggleFirst),
            ]))
        }
    }

    let mut driver = AppDriver::new(|_| FileSelection {
        items: [true, false],
    });
    assert_eq!(driver.check_state("Archive"), Some(CheckState::Mixed));
    assert_eq!(driver.check_state("Track 1"), Some(CheckState::Checked));

    driver.press_as(Role::CheckBox, "Archive");
    assert_eq!(driver.check_state("Archive"), Some(CheckState::Checked));

    driver.press("Track 1");
    assert_eq!(driver.check_state("Track 1"), Some(CheckState::Unchecked));
    assert_eq!(driver.check_state("Archive"), Some(CheckState::Mixed));

    driver.focus("Archive");
    driver.shortcut("Return");
    assert_eq!(driver.check_state("Archive"), Some(CheckState::Checked));
    driver.shortcut("Return");
    assert_eq!(driver.check_state("Archive"), Some(CheckState::Unchecked));
}

#[test]
fn driver_exposes_drawn_backgrounds_with_hover_fill_and_drawn_radii() {
    use crate::{WidgetLook, overlay};

    struct Boxes;

    impl Component for Boxes {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn view(&self, _: &Context) -> Vec<Surface<()>> {
            let content = crate::col![
                overlay![empty().min_size(80.0, 40.0)]
                    .washed_item(false)
                    .radius(meridian_style::control_radius(40.0))
                    .on_press(())
                    .key("unselected"),
                overlay![empty().min_size(80.0, 40.0)]
                    .washed_item(true)
                    .radius(meridian_style::control_radius(40.0))
                    .on_press(())
                    .key("selected"),
            ]
            .spacing(10.0)
            .align(crate::Align::Start, crate::Align::Start);
            vec![window(
                "boxes",
                WindowOptions::default().size(200, 120),
                content,
            )]
        }
    }

    let mut driver = Driver::with_size(200.0, 120.0, |_| Boxes);
    assert_eq!(driver.drawn_background_of_key("missing"), None);
    assert_eq!(driver.drawn_background_of_key("unselected"), None);

    let selected = driver
        .drawn_background_of_key("selected")
        .expect("selected tile paints a background");
    assert!((selected.rect.y - 50.0).abs() < 0.5);
    assert!((selected.rect.width - 80.0).abs() < 0.5);
    assert!((selected.rect.height - 40.0).abs() < 0.5);
    assert!(selected.radii[0] > 0.0 && selected.radii[0] < 20.0);
    assert!(driver.drawn_backgrounds().contains(&selected));

    driver.pointer_move(40.0, 20.0);
    let unselected_hover = driver
        .drawn_background_of_key("unselected")
        .expect("hovered unselected tile paints a background");

    driver.pointer_move(40.0, 70.0);
    let selected_hover = driver
        .drawn_background_of_key("selected")
        .expect("hovered selected tile paints a background");
    assert_ne!(unselected_hover.color, selected_hover.color);
    assert_ne!(selected.color, selected_hover.color);
}

#[test]
fn drawn_background_excludes_fading_out_and_scales_bounds() {
    use crate::{Spring, WidgetLook, WidgetMotion, overlay, paint};

    struct ScaledAndFading;

    impl Component for ScaledAndFading {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn view(&self, _: &Context) -> Vec<Surface<()>> {
            let content = crate::col![
                overlay![empty().min_size(80.0, 40.0)]
                    .washed_item(false)
                    .color_transition(Spring::QUICK)
                    .on_press(())
                    .key("fading"),
                overlay![empty().min_size(80.0, 40.0)]
                    .background(paint::ACCENT)
                    .radius(10.0)
                    .scale(0.5)
                    .key("scaled"),
            ]
            .spacing(10.0)
            .align(crate::Align::Start, crate::Align::Start);
            vec![window(
                "scaled-fading",
                WindowOptions::default().size(200, 120),
                content,
            )]
        }
    }

    let mut driver = Driver::with_size(200.0, 120.0, |_| ScaledAndFading);
    driver.pointer_move(40.0, 20.0);
    assert!(driver.drawn_background_of_key("fading").is_some());
    driver.pointer_leave();
    assert_eq!(driver.drawn_background_of_key("fading"), None);

    let scaled = driver
        .drawn_background_of_key("scaled")
        .expect("scaled box drawn");
    assert!((scaled.rect.x - 20.0).abs() < 0.5);
    assert!((scaled.rect.y - 60.0).abs() < 0.5);
    assert!((scaled.rect.width - 40.0).abs() < 0.5);
    assert!((scaled.rect.height - 20.0).abs() < 0.5);
    assert!(scaled.radii[0] > 0.0 && scaled.radii[0] < 10.0);
}

#[test]
fn drawn_glass_of_key_reports_glass_nodes_and_omits_plain_views() {
    use crate::{
        WidgetLayout,
        canvas::Contrast,
        style::{Choices, Scheme, Tier},
        surface::WidgetMaterial,
    };

    struct GlassProbe;

    impl Component for GlassProbe {
        type Message = ();

        fn choices(&self, _session: Choices) -> Choices {
            Choices {
                scheme: Scheme::Dark,
                glass: true,
                ..Choices::default()
            }
        }

        fn update(&mut self, (): ()) {}

        fn view(&self, _: &Context) -> Vec<Surface<()>> {
            let content = crate::col![
                empty().min_size(80.0, 40.0).part(Tier::Card).key("card"),
                empty().min_size(80.0, 40.0).frosted_frame().key("frame"),
                empty().min_size(80.0, 40.0).key("plain"),
            ]
            .align(crate::Align::Start, crate::Align::Start);
            vec![window(
                "glass-probe",
                WindowOptions::default().size(200, 160),
                content,
            )]
        }
    }

    let driver = Driver::with_size(200.0, 160.0, |_| GlassProbe);
    assert_eq!(driver.drawn_glass_of_key("missing"), None);
    assert_eq!(driver.drawn_glass_of_key("plain"), None);

    let card = driver.drawn_glass_of_key("card").expect("card glass");
    assert_eq!(card.contrast, Contrast::None);
    assert_eq!(card.at_edge, [true; 4]);
    assert!(!card.behind_window);

    let frame = driver.drawn_glass_of_key("frame").expect("frame glass");
    assert_eq!(frame.contrast, Contrast::None);
    assert_eq!(frame.at_edge, [true; 4]);
    assert!(frame.behind_window);
}
#[test]
fn context_clock_24h_defaults_true_and_propagates_to_main_and_extra_windows() {
    use crate::ExtraWindow;

    struct ClockApp;

    impl App for ClockApp {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, cx: &Context) -> Body<()> {
            let text = if cx.clock_24h() {
                "main:24h"
            } else {
                "main:12h"
            };
            Body::page(Page::new(label(text)))
        }

        fn windows(&self) -> Vec<ExtraWindow<()>> {
            vec![ExtraWindow::new("secondary", "Secondary", |cx| {
                let text = if cx.clock_24h() {
                    "extra:24h"
                } else {
                    "extra:12h"
                };
                Body::page(Page::new(label(text)))
            })]
        }
    }

    let mut driver = AppDriver::new(|_| ClockApp);
    assert!(driver.shows("main:24h"));
    assert!(driver.shows("extra:24h"));

    driver.set_clock_24h(false);
    assert!(driver.shows("main:12h"));
    assert!(driver.shows("extra:12h"));
    assert!(!driver.shows("main:24h"));
    assert!(!driver.shows("extra:24h"));

    driver.set_clock_24h(true);
    assert!(driver.shows("main:24h"));
    assert!(driver.shows("extra:24h"));
}

#[test]
fn sender_raise_and_raise_window_record_tokenless_activations() {
    struct RaiseApp;

    impl App for RaiseApp {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, _: &Context) -> crate::Body<()> {
            crate::Body::page(crate::Page::new(crate::label("Player")))
        }
    }

    let mut driver = AppDriver::new(|_| RaiseApp);
    assert_eq!(driver.raised_count(), 0);
    assert!(!driver.raised_window("inspector"));

    driver.sender().raise();
    driver.sender().raise_window("inspector");
    driver.settle();

    assert_eq!(driver.raised_count(), 1);
    assert!(driver.raised_window("inspector"));
    assert!(!driver.raised_window("other"));
}

#[test]
fn driver_resolves_file_picture_aspect_fit_in_wide_and_narrow_panes() {
    use std::path::PathBuf;

    use crate::{Align, Placed, fitted_picture};

    #[derive(Clone)]
    enum Msg {
        Placed(Placed),
        SetPath(PathBuf),
    }

    struct PictureApp {
        path: PathBuf,
        placed: Option<Placed>,
    }

    impl App for PictureApp {
        type Message = Msg;

        fn update(&mut self, message: Msg) {
            match message {
                Msg::Placed(placed) => self.placed = Some(placed),
                Msg::SetPath(path) => self.path = path,
            }
        }

        fn body(&self, _: &Context) -> Body<Msg> {
            Body::page(Page::new(
                fitted_picture(&self.path)
                    .aspect_fit(280.0, 320.0)
                    .align(Align::Start, Align::Start)
                    .on_placed(Msg::Placed),
            ))
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let photo = dir.path().join("landscape.png");
    let file = std::fs::File::create(&photo).expect("create png");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 600, 300);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&vec![0xFF; 600 * 300 * 4]))
        .expect("write png");

    let mut driver = AppDriver::with_size(600.0, 500.0, |_| PictureApp {
        path: photo,
        placed: None,
    });
    let wide = driver
        .with(|app| app.placed)
        .expect("placed in wide window");
    assert_eq!((wide.width, wide.height), (280.0, 140.0));

    driver.resize(200.0, 500.0);
    let narrow = driver
        .with(|app| app.placed)
        .expect("placed in narrow window");
    assert_eq!((narrow.width, narrow.height), (200.0, 100.0));

    driver.send(Msg::SetPath(dir.path().join("missing.png")));
    let missing = driver
        .with(|app| app.placed)
        .expect("placed for missing file");
    assert_eq!((missing.width, missing.height), (0.0, 0.0));
}

#[test]
fn driver_resolves_file_picture_aspect_fit_inside_lazy_list_and_narrow_responsive() {
    use std::path::PathBuf;

    use crate::{
        Align, Axis, Key, Widget, fitted_picture, lazy_list, responsive, scroll,
        tree::{Node, Place},
    };

    fn find_place<M>(node: &Node<M>, key: Key) -> Option<Place> {
        if node.key == Some(key) {
            return Some(node.place);
        }
        node.children
            .iter()
            .filter(|child| node.shown.shows(child))
            .find_map(|child| find_place(child, key))
    }

    struct LazyResponsiveApp {
        photo: PathBuf,
    }

    impl App for LazyResponsiveApp {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, _: &Context) -> Body<()> {
            let row_photo = self.photo.clone();
            let list = scroll(
                Axis::Down,
                lazy_list(6, 140.0, move |at| {
                    fitted_picture(&row_photo)
                        .aspect_fit(280.0, 320.0)
                        .align(Align::Start, Align::Start)
                        .key(("row-pic", at))
                }),
            )
            .min_size(300.0, 300.0);
            let switched = responsive(
                600.0,
                crate::overlay![
                    fitted_picture(&self.photo)
                        .aspect_fit(200.0, 200.0)
                        .align(Align::Start, Align::Start)
                        .key("narrow-pic")
                ],
                crate::empty().key("wide-placeholder"),
            );
            Body::page(Page::new(crate::column![switched, list]))
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let photo = dir.path().join("sample.png");
    let file = std::fs::File::create(&photo).expect("create png");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 600, 300);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&vec![0xFF; 600 * 300 * 4]))
        .expect("write png");

    let driver = AppDriver::with_size(400.0, 600.0, |_| LazyResponsiveApp { photo });
    let root = &driver.0.surfaces[0].root;
    let narrow = find_place(root, Key::of("narrow-pic")).expect("narrow responsive picture");
    assert_eq!((narrow.width, narrow.height), (200.0, 100.0));
    let row0 = find_place(root, Key::of(("row-pic", 0_usize))).expect("lazy row 0 picture");
    assert_eq!((row0.width, row0.height), (280.0, 140.0));
    let row1 = find_place(root, Key::of(("row-pic", 1_usize))).expect("lazy row 1 picture");
    assert_eq!((row1.width, row1.height), (280.0, 140.0));
}

#[test]
fn sender_clipboard_presence_reflects_seeded_and_copied_state() {
    use crate::clipboard::{ClipboardFiles, ClipboardImage};

    #[derive(Clone)]
    enum Msg {
        CopyText,
        CopyImage,
    }

    struct ClipApp {
        sender: Sender<Msg>,
    }

    impl App for ClipApp {
        type Message = Msg;

        fn update(&mut self, message: Msg) {
            match message {
                Msg::CopyText => self.sender.copy_text("hello"),
                Msg::CopyImage => self.sender.copy_image("image/png", vec![1, 2, 3]),
            }
        }

        fn body(&self, _: &Context) -> Body<Msg> {
            Body::page(Page::new(crate::col![
                button("Copy Text").on_press(Msg::CopyText),
                button("Copy Image").on_press(Msg::CopyImage),
            ]))
        }
    }

    let mut driver = AppDriver::new(|sender| ClipApp { sender });
    let sender = driver.with(|app| app.sender.clone());
    let mapped = sender.map(|()| Msg::CopyText);

    assert!(!sender.has_clipboard_text());
    assert!(!sender.has_clipboard_files());
    assert!(!sender.has_clipboard_image());

    driver.set_clipboard_text(Some("seed"));
    assert!(sender.has_clipboard_text());
    assert!(mapped.has_clipboard_text());
    assert!(!sender.has_clipboard_files());
    assert!(!sender.has_clipboard_image());

    driver.set_clipboard_text(None::<String>);
    assert!(!sender.has_clipboard_text());

    driver.press("Copy Text");
    assert!(sender.has_clipboard_text());

    driver.set_clipboard_image(Some(ClipboardImage {
        mime: "image/png".to_owned(),
        bytes: vec![0x89, 0x50],
    }));
    assert!(sender.has_clipboard_image());

    driver.set_clipboard_files(Some(ClipboardFiles {
        uris: vec!["file:///tmp/photo.png".to_owned()],
        cut: false,
    }));
    assert!(sender.has_clipboard_files());
    assert!(
        !sender.has_clipboard_image(),
        "file offers suppress has_clipboard_image just as Display::has_clipboard_image does"
    );

    driver.set_clipboard_files(None);
    assert!(!sender.has_clipboard_files());
    assert!(sender.has_clipboard_image());

    driver.set_clipboard_image(None);
    assert!(!sender.has_clipboard_image());

    driver.press("Copy Image");
    assert!(sender.has_clipboard_image());
}

#[derive(Clone)]
enum ExportTestMsg {
    ExportMain,
    ExportKey(&'static str),
    OpenAndExportInspector,
    CloseInspector,
    CloseMain,
    Exported(&'static str, Option<crate::Exported>),
}

struct ExportTestApp {
    sender: Sender<ExportTestMsg>,
    inspector_open: bool,
    received: Vec<(&'static str, Option<String>)>,
}

impl App for ExportTestApp {
    type Message = ExportTestMsg;

    fn update(&mut self, message: ExportTestMsg) {
        match message {
            ExportTestMsg::ExportMain => {
                self.sender
                    .export_window(|exported| ExportTestMsg::Exported("main", exported));
            }
            ExportTestMsg::ExportKey(key) => {
                self.sender
                    .export_window_on(key, move |exported| ExportTestMsg::Exported(key, exported));
            }
            ExportTestMsg::OpenAndExportInspector => {
                self.inspector_open = true;
                self.sender.export_window_on("inspector", |exported| {
                    ExportTestMsg::Exported("inspector", exported)
                });
            }
            ExportTestMsg::CloseInspector => self.inspector_open = false,
            ExportTestMsg::CloseMain => self.sender.close(),
            ExportTestMsg::Exported(tag, exported) => {
                self.received
                    .push((tag, exported.map(|handle| handle.handle().to_owned())));
            }
        }
    }

    fn body(&self, _: &Context) -> Body<ExportTestMsg> {
        Body::page(Page::new(label("Main")).title("Main"))
    }

    fn windows(&self) -> Vec<crate::ExtraWindow<ExportTestMsg>> {
        if !self.inspector_open {
            return Vec::new();
        }
        vec![crate::ExtraWindow::new("inspector", "Inspector", |_| {
            Body::page(Page::new(label("Inspector")).title("Inspector"))
        })]
    }
}

#[test]
fn app_driver_exports_main_and_extra_windows_and_respects_overrides() {
    let mut driver = AppDriver::new(|sender| ExportTestApp {
        sender,
        inspector_open: false,
        received: Vec::new(),
    });

    driver.send(ExportTestMsg::ExportMain);
    driver.send(ExportTestMsg::ExportKey("main"));
    driver.send(ExportTestMsg::ExportKey("inspector"));
    driver.send(ExportTestMsg::OpenAndExportInspector);

    driver.set_export_handle("inspector", Some("insp-custom-7"));
    driver.send(ExportTestMsg::ExportKey("inspector"));

    driver.set_export_enabled(false);
    driver.send(ExportTestMsg::ExportMain);
    driver.set_export_enabled(true);

    driver.send(ExportTestMsg::CloseInspector);
    driver.send(ExportTestMsg::ExportKey("inspector"));

    driver.send(ExportTestMsg::CloseMain);
    driver.send(ExportTestMsg::ExportMain);

    let received = driver.with(|app| app.received.clone());
    assert_eq!(received.len(), 8);
    assert!(
        received[0].0 == "main"
            && received[0]
                .1
                .as_deref()
                .is_some_and(|handle| !handle.is_empty()),
        "main export should return a non-empty synthetic handle: {:?}",
        received[0]
    );
    assert!(
        received[1].0 == "main"
            && received[1]
                .1
                .as_deref()
                .is_some_and(|handle| !handle.is_empty())
            && received[1].1 != received[0].1,
        "consecutive default exports should return distinct handles: {:?}",
        &received[..2]
    );
    assert_eq!(received[2], ("inspector", None));
    assert!(
        received[3].0 == "inspector"
            && received[3]
                .1
                .as_deref()
                .is_some_and(|handle| !handle.is_empty()),
        "newly opened extra window should export in the same update cycle: {:?}",
        received[3]
    );
    assert_eq!(received[4], ("inspector", Some("insp-custom-7".to_owned())));
    assert_eq!(received[5], ("main", None));
    assert_eq!(received[6], ("inspector", None));
    assert_eq!(received[7], ("main", None));
}

#[test]
fn driver_layer_only_component_returns_none_for_window_export() {
    use crate::surface::{LayerOptions, layer};

    #[derive(Clone)]
    enum Msg {
        Export,
        Got(Option<crate::Exported>),
    }

    struct LayerOnly {
        sender: Sender<Msg>,
        got: Vec<Option<String>>,
    }

    impl Component for LayerOnly {
        type Message = Msg;

        fn update(&mut self, message: Msg) {
            match message {
                Msg::Export => self.sender.export_window(Msg::Got),
                Msg::Got(exported) => {
                    self.got
                        .push(exported.map(|handle| handle.handle().to_owned()));
                }
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
            vec![layer(
                "bar",
                LayerOptions::new().namespace("bar"),
                label("Bar"),
            )]
        }
    }

    let mut driver = Driver::new(|sender| LayerOnly {
        sender,
        got: Vec::new(),
    });
    driver.send(Msg::Export);
    assert_eq!(driver.with(|comp| comp.got.clone()), vec![None]);
}

#[derive(Clone)]
enum LockAppMsg {
    LockMain,
    UnlockMain,
    OpenAndLockVm,
    UnlockVm,
    CloseVm,
    MainLockChanged(bool),
    VmLockChanged(bool),
    VmRelative(crate::RelativePointerEvent),
}

struct LockTestApp {
    sender: Sender<LockAppMsg>,
    vm_open: bool,
    main_events: Vec<bool>,
    vm_events: Vec<bool>,
    vm_rel_msg: Vec<crate::RelativePointerEvent>,
    main_rel_direct: Rc<std::cell::RefCell<Vec<crate::RelativePointerEvent>>>,
}

impl App for LockTestApp {
    type Message = LockAppMsg;

    fn update(&mut self, message: LockAppMsg) {
        match message {
            LockAppMsg::LockMain => self.sender.lock_pointer(),
            LockAppMsg::UnlockMain => self.sender.unlock_pointer(),
            LockAppMsg::OpenAndLockVm => {
                self.vm_open = true;
                self.sender.lock_pointer_on("vm");
            }
            LockAppMsg::UnlockVm => self.sender.unlock_pointer_on("vm"),
            LockAppMsg::CloseVm => self.vm_open = false,
            LockAppMsg::MainLockChanged(locked) => self.main_events.push(locked),
            LockAppMsg::VmLockChanged(locked) => self.vm_events.push(locked),
            LockAppMsg::VmRelative(ev) => self.vm_rel_msg.push(ev),
        }
    }

    fn body(&self, _: &Context) -> Body<LockAppMsg> {
        let log = Rc::clone(&self.main_rel_direct);
        let stage = empty()
            .expand()
            .on_pointer_lock(LockAppMsg::MainLockChanged)
            .on_relative_pointer_direct(move |ev| {
                log.borrow_mut().push(ev);
                true
            });
        Body::page(Page::new(stage).title("Main"))
    }

    fn windows(&self) -> Vec<crate::ExtraWindow<LockAppMsg>> {
        if !self.vm_open {
            return Vec::new();
        }
        vec![crate::ExtraWindow::new("vm", "VM", |_| {
            Body::page(
                Page::new(
                    empty()
                        .expand()
                        .on_pointer_lock(LockAppMsg::VmLockChanged)
                        .on_relative_pointer(LockAppMsg::VmRelative),
                )
                .title("VM"),
            )
        })]
    }
}

#[test]
fn app_driver_simulates_pointer_lock_grant_revoke_and_relative_motion() {
    let direct_log = Rc::new(std::cell::RefCell::new(Vec::new()));
    let direct_clone = Rc::clone(&direct_log);
    let mut driver = AppDriver::new(|sender| LockTestApp {
        sender,
        vm_open: false,
        main_events: Vec::new(),
        vm_events: Vec::new(),
        vm_rel_msg: Vec::new(),
        main_rel_direct: direct_clone,
    });

    assert!(!driver.pointer_locked());
    driver.send(LockAppMsg::LockMain);
    assert!(driver.pointer_locked());
    assert!(driver.pointer_locked_on("main"));
    assert_eq!(driver.with(|app| app.main_events.clone()), vec![true]);

    driver.relative_pointer_move(10.0, -4.5);
    assert_eq!(direct_log.borrow().len(), 1);
    assert!((direct_log.borrow()[0].dx - 10.0).abs() < 1e-6);
    assert!((direct_log.borrow()[0].dy - (-4.5)).abs() < 1e-6);

    driver.send(LockAppMsg::UnlockMain);
    assert!(!driver.pointer_locked());
    assert_eq!(
        driver.with(|app| app.main_events.clone()),
        vec![true, false]
    );

    driver.send(LockAppMsg::LockMain);
    assert!(driver.pointer_locked());
    driver.revoke_pointer_lock();
    assert!(!driver.pointer_locked());
    assert_eq!(
        driver.with(|app| app.main_events.clone()),
        vec![true, false, true, false]
    );

    // Lock secondary window opened in same update, deliver custom RelativePointerEvent.
    driver.send(LockAppMsg::OpenAndLockVm);
    assert!(driver.pointer_locked_on("vm"));
    let custom = crate::RelativePointerEvent::new(3.0, 2.0, 1.5, 1.0, 77_000);
    driver.relative_pointer_motion(custom);
    assert_eq!(driver.with(|app| app.vm_rel_msg.clone()), vec![custom]);

    // Unlocking the main window leaves an extra window's lock intact; only
    // unlock_pointer_on("vm") releases it.
    driver.send(LockAppMsg::UnlockMain);
    assert!(driver.pointer_locked_on("vm"));
    assert_eq!(driver.with(|app| app.vm_events.clone()), vec![true]);

    driver.send(LockAppMsg::UnlockVm);
    assert!(!driver.pointer_locked());
    assert_eq!(driver.with(|app| app.vm_events.clone()), vec![true, false]);

    // Unsupported compositor ignores lock requests cleanly.
    driver.set_pointer_lock_supported(false);
    driver.send(LockAppMsg::LockMain);
    assert!(!driver.pointer_locked());
    driver.set_pointer_lock_supported(true);

    // Closing a locked window clears driver lock state.
    driver.send(LockAppMsg::OpenAndLockVm);
    assert!(driver.pointer_locked_on("vm"));
    driver.send(LockAppMsg::CloseVm);
    assert!(!driver.pointer_locked());
}
