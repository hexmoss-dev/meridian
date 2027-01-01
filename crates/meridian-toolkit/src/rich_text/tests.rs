use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_canvas::{FillRule, NodeData, PathElement, Point, Rect};
use meridian_style::{Choices, Scheme, Style};
use meridian_text::Typesetter;

use super::*;
use crate::{
    App, Axis, Body, Context, Cursor, Page, Role, WidgetAccess, WidgetLayout,
    draw::{Drawing, Ids, Leaving},
    focus::{Clip, Focus},
    input::Fingers,
    layout::LabelKey,
    paint as theme_paint,
    seat::Input,
    testing::AppDriver,
    tree::{Node, Place, Shown},
    view::{Finger, Keystroke, Keysym, Modifiers, View},
};

struct StubFonts;
impl crate::draw::Fonts for StubFonts {
    fn font(
        &mut self,
        _: &mut Typesetter,
        _: &meridian_text::FontData,
        _: &[i16],
    ) -> Option<meridian_canvas::FontId> {
        Some(meridian_canvas::FontId(1))
    }
}

struct StubPictures;
impl crate::draw::Pictures for StubPictures {
    fn picture(
        &mut self,
        _: &std::path::Path,
        _: (f32, f32),
        _: bool,
    ) -> Option<(meridian_canvas::ImageId, (u32, u32))> {
        None
    }
}

fn render_rich<M>(
    root: &mut Node<M>,
    style: &Style,
    width: f32,
    height: f32,
    typesetter: &mut Typesetter,
    typing: bool,
) -> Vec<NodeData> {
    root.touched.typing = typing;
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        typesetter,
    );
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    let mut drawing = Drawing {
        typesetter,
        fonts: &mut StubFonts,
        pictures: &mut StubPictures,
        ids: &mut ids,
        edits: &mut edits,
        signals: [style.error.color, style.warning.color, style.success.color],
        foreground: style.dialog.foreground,
        ground: style.dialog.background,
        focus_ring: (style.accent.color, 2.0),
        selection: style.selection(),
        link: style.accent.color,
        default_link: style.accent.color,
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: false,
        leaving: Leaving::Allowed,
        mode: crate::draw::DrawMode::default(),
        scale: 2.0,
        now: Instant::now(),
        blinks_until: None,
        surface: None,
    };
    let Shown::RichText(rich) = &mut root.shown else {
        panic!("expected Shown::RichText");
    };
    paint_rich_text(
        &mut drawing,
        rich,
        typing,
        Place {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        root.layout.align,
    )
}

fn key_event(keysym: Keysym, control: bool, shift: bool) -> Keystroke {
    Keystroke {
        keysym,
        plain: keysym,
        text: String::new(),
        modifiers: Modifiers {
            shift,
            control,
            ..Modifiers::default()
        },
        pressed: true,
        repeat: false,
        keycode: 0,
        latin_keysym: Some(keysym),
    }
}

#[test]
fn plain_text_and_find_matches_handle_mixed_runs_inline_boxes_and_unicode() {
    let runs = RichTextBuilder::new()
        .text("Solve ")
        .push(RichRun::text("Alpha").bold())
        .text(" + ")
        .inline_box(24.0, 12.0, 4.0, "x^2", |_, _| {})
        .text(" and ALPHA + ")
        .push(RichRun::text("Привіт").italic())
        .into_runs();

    let text = plain_text(&runs);
    assert_eq!(text, "Solve Alpha + x^2 and ALPHA + Привіт");

    assert_eq!(
        find_matches(&runs, "", false),
        [] as [std::ops::Range<usize>; 0]
    );
    assert_eq!(
        find_matches(&runs, "missing", false),
        [] as [std::ops::Range<usize>; 0]
    );

    let insensitive = find_matches(&runs, "alpha", false);
    assert_eq!(insensitive.len(), 2);
    assert_eq!(&text[insensitive[0].clone()], "Alpha");
    assert_eq!(&text[insensitive[1].clone()], "ALPHA");

    let sensitive = find_matches(&runs, "ALPHA", true);
    assert_eq!(sensitive.len(), 1);
    assert_eq!(&text[sensitive[0].clone()], "ALPHA");

    let formula = find_matches(&runs, "x^2", true);
    assert_eq!(formula.len(), 1);
    assert_eq!(&text[formula[0].clone()], "x^2");

    let cyrillic = find_matches(&runs, "привіт", false);
    assert_eq!(cyrillic.len(), 1);
    assert_eq!(&text[cyrillic[0].clone()], "Привіт");
}

#[test]
fn styled_run_layout_wrapping_and_inline_box_baseline_positioning() {
    let seen_rect: Rc<RefCell<Option<(Rect, f32, f32)>>> = Rc::new(RefCell::new(None));
    let capture = Rc::clone(&seen_rect);
    let runs = vec![
        RichRun::text("Before "),
        RichRun::text("code").code(),
        RichRun::text(" "),
        RichRun::inline_box(40.0, 15.0, 5.0, "E=mc^2", move |cx, rect| {
            *capture.borrow_mut() = Some((rect, cx.baseline(), cx.scale()));
            cx.fill_rect(rect, cx.foreground());
        }),
        RichRun::text(" after some trailing words to trigger wrapping"),
    ];

    let style = Style::new(Choices::default());
    let mut view: View<()> = rich_text(runs).into();
    view.in_style(&style);
    let mut node = Node::new(view);
    let mut typesetter = Typesetter::default();

    let (min_w, nat_w) = node.measure(Axis::Across, None, &mut typesetter);
    assert!(
        min_w >= 40.0,
        "min width must accommodate inline box: {min_w}"
    );
    assert!(nat_w > min_w);

    let (_, wide_h) = node.measure(Axis::Down, Some(600.0), &mut typesetter);
    let (_, narrow_h) = node.measure(Axis::Down, Some(120.0), &mut typesetter);
    assert!(
        narrow_h > wide_h,
        "narrow width must wrap to more lines ({narrow_h} <= {wide_h})"
    );

    let nodes = render_rich(&mut node, &style, 600.0, wide_h, &mut typesetter, false);
    let (rect, baseline, scale) = seen_rect
        .borrow()
        .expect("inline box paint callback must run");
    assert!((rect.width - 40.0).abs() < 0.01);
    assert!((rect.height - 20.0).abs() < 0.01);
    assert!((baseline - (rect.y + 15.0)).abs() < 0.01);
    assert!((scale - 2.0).abs() < f32::EPSILON);

    let glyph_baseline = match &node.shown {
        Shown::RichText(rich) => {
            rich.shown()
                .expect("laid out set")
                .runs
                .iter()
                .flat_map(|r| &r.glyphs)
                .next()
                .expect("glyph")
                .y
        }
        _ => panic!("expected RichText"),
    };
    assert!(
        (baseline - glyph_baseline).abs() < 1.5,
        "inline box baseline ({baseline}) must align with text baseline ({glyph_baseline})"
    );
    // Code chip + inline box rect should both appear in emitted Rectangle nodes.
    let rect_count = nodes
        .iter()
        .filter(|n| matches!(n, NodeData::Rectangle(_)))
        .count();
    assert!(rect_count >= 2, "expected code chip and inline box rects");
}

#[test]
fn hit_testing_selection_extraction_and_keyboard_copy_across_inline_box() {
    let runs = vec![
        RichRun::text("Click "),
        RichRun::text("docs").link("https://example.org/docs"),
        RichRun::text(" + "),
        RichRun::inline_box(28.0, 11.0, 3.0, "a+b", |_, _| {}),
        RichRun::text(" end"),
    ];
    let style = Style::new(Choices::default());
    let mut view: View<()> = rich_text(runs).into();
    view.in_style(&style);
    let mut node = Node::new(view);
    let mut typesetter = Typesetter::default();
    let _ = render_rich(&mut node, &style, 400.0, 60.0, &mut typesetter, true);

    let Shown::RichText(rich) = &mut node.shown else {
        panic!("expected RichText");
    };
    let spots = rich.shown().expect("set").spots.clone();
    let link_spot = spots
        .iter()
        .find(|s| s.text.start >= "Click ".len() && s.text.end <= "Click docs".len())
        .expect("link spot");
    let link_pt = (
        f32::midpoint(link_spot.left, link_spot.right),
        f32::midpoint(link_spot.top, link_spot.bottom),
    );
    assert_eq!(rich.link_href_at(link_pt), Some("https://example.org/docs"));

    let plain_spot = &spots[0];
    let plain_pt = (
        f32::midpoint(plain_spot.left, plain_spot.right),
        f32::midpoint(plain_spot.top, plain_spot.bottom),
    );
    assert_eq!(rich.link_href_at(plain_pt), None);

    // Drag selection from start of "docs" past the inline box to " end".
    let last_spot = spots.last().expect("last spot");
    rich.point((link_spot.left, link_pt.1), false);
    rich.point(
        (
            last_spot.right,
            f32::midpoint(last_spot.top, last_spot.bottom),
        ),
        true,
    );
    assert_eq!(rich.selected_text().as_deref(), Some("docs + a+b end"));
    assert_ne!(rich.selection_boxes(), [] as [[f32; 4]; 0]);

    // Ctrl+C returns Copy with flattened alt_text.
    match rich.key(&key_event(Keysym::c, true, false)) {
        LabelKey::Copy(copied) => assert_eq!(copied, "docs + a+b end"),
        _ => panic!("expected LabelKey::Copy"),
    }

    // Escape clears selection; Ctrl+A selects everything.
    assert!(matches!(
        rich.key(&key_event(Keysym::Escape, false, false)),
        LabelKey::Changed
    ));
    assert_eq!(rich.selected_text(), None);
    assert!(matches!(
        rich.key(&key_event(Keysym::a, true, false)),
        LabelKey::Changed
    ));
    assert_eq!(
        rich.selected_text().as_deref(),
        Some("Click docs + a+b end")
    );
}

#[test]
fn decorations_search_highlights_and_themes_paint_distinct_fills() {
    let runs = vec![
        RichRun::text("Normal "),
        RichRun::text("under").underline(),
        RichRun::text(" "),
        RichRun::text("strike").strikethrough(),
        RichRun::text(" "),
        RichRun::text("code").code(),
        RichRun::text(" "),
        RichRun::text("highlight target and target"),
    ];
    let matches = find_matches(&runs, "target", false);
    assert_eq!(matches.len(), 2);

    for scheme in [Scheme::Light, Scheme::Dark] {
        let style = Style::new(Choices {
            scheme,
            ..Choices::default()
        });
        let mut view: View<()> = rich_text(runs.clone())
            .highlights(matches.clone(), Some(1))
            .into();
        view.in_style(&style);
        let mut node = Node::new(view);
        let mut typesetter = Typesetter::default();
        let nodes = render_rich(&mut node, &style, 500.0, 80.0, &mut typesetter, false);

        let rects: Vec<&Rectangle> = nodes
            .iter()
            .filter_map(|n| match n {
                NodeData::Rectangle(rect) => Some(rect),
                _ => None,
            })
            .collect();
        let passive_expected = meridian_style::alpha(style.warning.color, 0.25);
        let active_expected = meridian_style::alpha(style.accent.color, 0.42);
        assert!(
            rects
                .iter()
                .any(|r| r.color.map(f32::to_bits) == passive_expected.map(f32::to_bits)),
            "passive search match rect missing in {scheme:?}"
        );
        assert!(
            rects
                .iter()
                .any(|r| r.color.map(f32::to_bits) == active_expected.map(f32::to_bits)),
            "active search match accent rect missing in {scheme:?}"
        );
        // Underline + strikethrough produce thin 1-2px horizontal rectangles.
        let thin_lines = rects.iter().filter(|r| r.rect.height <= 3.0).count();
        assert!(
            thin_lines >= 2,
            "expected underline and strikethrough rects, got {thin_lines}"
        );
    }
}

#[test]
fn callout_box_builds_tinted_container_with_optional_accent_bar() {
    let style = Style::new(Choices::default());
    let mut plain_quote: View<()> = callout_box(None, rich_text([RichRun::text("Quote")]));
    plain_quote.in_style(&style);
    let plain_node = Node::new(plain_quote);
    assert!(plain_node.look.clip);
    assert!(plain_node.look.fill.is_some());

    let mut accented: View<()> = callout_box(
        Some(theme_paint::ACCENT_TEXT),
        rich_text([RichRun::text("Note callout")]),
    );
    accented.in_style(&style);
    let accented_node = Node::new(accented);
    assert!(accented_node.look.clip);
    assert_eq!(accented_node.children.len(), 2);
}

struct PreviewPositions {
    link: (f32, f32),
    start: (f32, f32),
    end: (f32, f32),
    inline_box_x: f32,
}

fn probe_preview_positions(
    runs: Vec<RichRun>,
    link_byte_start: usize,
    link_byte_end: usize,
) -> PreviewPositions {
    let style = Style::new(Choices::default());
    let mut probe_view: View<()> = rich_text(runs).into();
    probe_view.in_style(&style);
    let mut probe = Node::new(probe_view);
    let mut ts = Typesetter::default();
    let _ = render_rich(&mut probe, &style, 640.0, 320.0, &mut ts, false);
    let Shown::RichText(rich_probe) = &probe.shown else {
        panic!("expected RichText");
    };
    let probe_set = rich_probe.shown().expect("probe set");
    let inline_box_x = probe_set.inline_boxes[0].x;
    let link_spot = probe_set
        .spots
        .iter()
        .find(|s| s.text.start >= link_byte_start && s.text.end <= link_byte_end)
        .expect("link spot");
    let first_spot = &probe_set.spots[0];
    let last_spot = probe_set.spots.last().expect("last spot");
    let y_origin = crate::toolbar_height(style.corner_scale);
    PreviewPositions {
        link: (
            f32::midpoint(link_spot.left, link_spot.right),
            y_origin + f32::midpoint(link_spot.top, link_spot.bottom),
        ),
        start: (
            first_spot.left + 1.0,
            y_origin + f32::midpoint(first_spot.top, first_spot.bottom),
        ),
        end: (
            last_spot.right + 4.0,
            y_origin + f32::midpoint(last_spot.top, last_spot.bottom),
        ),
        inline_box_x,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum PreviewMsg {
    ClickedLink(String),
    HoveredLink(Option<String>),
    SetQuery(String, Option<usize>),
}

struct PreviewApp {
    clicked: Vec<String>,
    hovered: Vec<Option<String>>,
    query: String,
    active_match: Option<usize>,
    inline_draws: Rc<Cell<usize>>,
    inline_rect: Rc<Cell<Option<(Rect, f32)>>>,
}

impl PreviewApp {
    fn runs(&self) -> Vec<RichRun> {
        let draws = Rc::clone(&self.inline_draws);
        let rect_slot = Rc::clone(&self.inline_rect);
        vec![
            RichRun::text("Read "),
            RichRun::text("bold ").bold(),
            RichRun::text("italic ").italic(),
            RichRun::text("code").code(),
            RichRun::text(" "),
            RichRun::text("Guide").link("https://example.org/guide"),
            RichRun::text(" "),
            RichRun::inline_box(36.0, 13.0, 5.0, "x^2", move |cx, rect| {
                draws.set(draws.get() + 1);
                rect_slot.set(Some((rect, cx.baseline())));
                cx.fill_path(
                    vec![
                        PathElement::Move(Point {
                            x: rect.x,
                            y: rect.y,
                        }),
                        PathElement::Line(Point {
                            x: rect.x + rect.width,
                            y: rect.y,
                        }),
                        PathElement::Line(Point {
                            x: rect.x + rect.width,
                            y: rect.y + rect.height,
                        }),
                        PathElement::Close,
                    ],
                    FillRule::NonZero,
                    cx.foreground(),
                );
            }),
            RichRun::text(" tail"),
        ]
    }
}

impl App for PreviewApp {
    type Message = PreviewMsg;

    fn update(&mut self, msg: PreviewMsg) {
        match msg {
            PreviewMsg::ClickedLink(href) => self.clicked.push(href),
            PreviewMsg::HoveredLink(href) => self.hovered.push(href),
            PreviewMsg::SetQuery(query, active) => {
                self.query = query;
                self.active_match = active;
            }
        }
    }

    fn body(&self, _: &Context) -> Body<PreviewMsg> {
        let runs = self.runs();
        let matches = find_matches(&runs, &self.query, false);
        let widget = rich_text(runs)
            .highlights(matches, self.active_match)
            .on_link(PreviewMsg::ClickedLink)
            .on_hover_link(PreviewMsg::HoveredLink)
            .align(Align::Start, Align::Start);
        Body::page(Page::new(widget).title("Preview"))
    }
}

#[test]
fn driver_mixed_style_links_drag_selection_copy_highlights_and_inline_box() {
    let draws = Rc::new(Cell::new(0_usize));
    let rect_slot = Rc::new(Cell::new(None));
    let mut driver = AppDriver::with_size(640.0, 320.0, {
        let app_draws = Rc::clone(&draws);
        let app_rect = Rc::clone(&rect_slot);
        move |_| PreviewApp {
            clicked: Vec::new(),
            hovered: Vec::new(),
            query: String::from("code"),
            active_match: Some(0),
            inline_draws: app_draws,
            inline_rect: app_rect,
        }
    });

    assert!(driver.shows("Read bold italic code Guide x^2 tail"));
    assert!(draws.get() >= 1, "inline box draw callback must run");
    let (ib_rect, ib_baseline) = rect_slot.get().expect("inline box rect recorded");
    assert!((ib_rect.width - 36.0).abs() < 0.01);
    assert!((ib_rect.height - 18.0).abs() < 0.01);
    assert!((ib_baseline - (ib_rect.y + 13.0)).abs() < 0.01);

    let link_start = "Read bold italic code ".len();
    let pos = probe_preview_positions(
        driver.with(PreviewApp::runs),
        link_start,
        link_start + "Guide".len(),
    );
    assert!((ib_rect.x - pos.inline_box_x).abs() < 1.0);

    driver.pointer_move(pos.link.0, pos.link.1);
    assert_eq!(driver.cursor(), Some(Cursor::Pointer));
    assert_eq!(
        driver.with(|app| app.hovered.clone()),
        vec![Some(String::from("https://example.org/guide"))]
    );

    driver.click_at(pos.link.0, pos.link.1);
    assert_eq!(
        driver.with(|app| app.clicked.clone()),
        vec![String::from("https://example.org/guide")]
    );

    driver.pointer_move(pos.start.0, pos.start.1);
    assert_eq!(driver.cursor(), Some(Cursor::Text));
    assert_eq!(driver.with(|app| app.hovered.last().cloned()), Some(None));

    let clicks_before = driver.with(|app| app.clicked.len());
    driver.drag_pointer(pos.start, pos.end);
    assert_eq!(
        driver.with(|app| app.clicked.len()),
        clicks_before,
        "dragging across a link must not fire on_link"
    );

    driver.shortcut("<Control>c");
    assert_eq!(
        driver.clipboard_text(),
        Some("Read bold italic code Guide x^2 tail")
    );

    driver.send(PreviewMsg::SetQuery(String::from("Guide"), Some(0)));
    assert!(driver.shows("Read bold italic code Guide x^2 tail"));
}

#[test]
fn double_click_selects_word_and_triple_click_selects_all_and_map_remaps_callbacks() {
    #[derive(Clone, Debug, PartialEq)]
    enum Inner {
        Link(String),
        Hover(Option<String>),
    }
    #[derive(Clone, Debug, PartialEq)]
    enum Outer {
        Wrap(Inner),
    }

    let style = Style::new(Choices::default());
    let inner: View<Inner> = rich_text([
        RichRun::text("alpha "),
        RichRun::text("beta").link("https://example.org/beta"),
        RichRun::text(" gamma"),
    ])
    .on_link(Inner::Link)
    .on_hover_link(Inner::Hover)
    .into();
    let mut mapped: View<Outer> = inner.map(Outer::Wrap);
    mapped.in_style(&style);
    let mut root = Node::new(mapped);
    let mut typesetter = Typesetter::default();
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 40.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut root, &mut typesetter, &mut Ids::default());

    let beta_pt = {
        let Shown::RichText(rich) = &root.shown else {
            panic!("expected RichText");
        };
        let spot = rich
            .shown()
            .expect("set")
            .spots
            .iter()
            .find(|s| s.text.start >= "alpha ".len() && s.text.end <= "alpha beta".len())
            .expect("beta spot");
        (
            f32::midpoint(spot.left, spot.right),
            f32::midpoint(spot.top, spot.bottom),
        )
    };

    // Hover + click through mapped view emits Outer::Wrap(Inner::*).
    let mut fingers = Fingers::default();
    let mut focus = Focus::default();
    focus.keyboard(true);
    let t0 = Instant::now();
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: beta_pt.0,
            y: beta_pt.1,
        },
        t0,
        t0,
        &mut told,
        &mut lifts,
    );
    assert_eq!(
        told,
        vec![Outer::Wrap(Inner::Hover(Some(String::from(
            "https://example.org/beta"
        ))))]
    );
    told.clear();

    // Double-click selects "beta", triple-click selects all.
    let t1 = t0 + Duration::from_millis(50);
    assert!(focus.pressed(&mut root, beta_pt, true, false, t0, &mut typesetter));
    assert!(focus.pressed(&mut root, beta_pt, true, false, t1, &mut typesetter));
    let copied_word = focus.key(
        &mut root,
        &key_event(Keysym::c, true, false),
        &mut typesetter,
        &mut told,
    );
    assert_eq!(copied_word, Some(Clip::Copy(String::from("beta"))));

    let t2 = t1 + Duration::from_millis(50);
    assert!(focus.pressed(&mut root, beta_pt, true, false, t2, &mut typesetter));
    let copied_all = focus.key(
        &mut root,
        &key_event(Keysym::c, true, false),
        &mut typesetter,
        &mut told,
    );
    assert_eq!(
        copied_all,
        Some(Clip::Copy(String::from("alpha beta gamma")))
    );
}

#[test]
fn non_selectable_rich_text_disables_selection_but_keeps_links_clickable() {
    #[derive(Clone, Debug, PartialEq)]
    enum Msg {
        Open(String),
    }

    struct NonSelApp {
        opened: Vec<String>,
    }

    impl App for NonSelApp {
        type Message = Msg;

        fn update(&mut self, msg: Msg) {
            let Msg::Open(href) = msg;
            self.opened.push(href);
        }

        fn body(&self, _: &Context) -> Body<Msg> {
            let view = rich_text([
                RichRun::text("Plain "),
                RichRun::text("Open").link("https://example.org/open"),
            ])
            .selectable(false)
            .on_link(Msg::Open)
            .role(Role::Document)
            .accessible_name("Summary")
            .align(Align::Start, Align::Start);
            Body::page(Page::new(view).title("NonSel"))
        }
    }

    let mut driver = AppDriver::with_size(400.0, 200.0, |_| NonSelApp { opened: Vec::new() });
    assert_eq!(driver.value_of("Summary").as_deref(), Some("Plain Open"));

    let style = Style::new(Choices::default());
    let mut probe_view: View<()> = rich_text([
        RichRun::text("Plain "),
        RichRun::text("Open").link("https://example.org/open"),
    ])
    .into();
    probe_view.in_style(&style);
    let mut probe = Node::new(probe_view);
    let mut ts = Typesetter::default();
    let _ = render_rich(&mut probe, &style, 400.0, 200.0, &mut ts, false);
    let Shown::RichText(rich_probe) = &probe.shown else {
        panic!("expected RichText");
    };
    let probe_set = rich_probe.shown().expect("set");
    let plain_spot = &probe_set.spots[0];
    let link_spot = probe_set
        .spots
        .iter()
        .find(|s| s.text.start >= "Plain ".len())
        .expect("Open spot");
    let y0 = crate::toolbar_height(style.corner_scale);

    driver.pointer_move(
        f32::midpoint(plain_spot.left, plain_spot.right),
        y0 + f32::midpoint(plain_spot.top, plain_spot.bottom),
    );
    assert_eq!(driver.cursor(), Some(Cursor::Default));

    let link_pt = (
        f32::midpoint(link_spot.left, link_spot.right),
        y0 + f32::midpoint(link_spot.top, link_spot.bottom),
    );
    driver.pointer_move(link_pt.0, link_pt.1);
    assert_eq!(driver.cursor(), Some(Cursor::Pointer));

    driver.click_at(link_pt.0, link_pt.1);
    assert_eq!(
        driver.with(|app| app.opened.clone()),
        vec![String::from("https://example.org/open")]
    );

    driver.shortcut("<Control>c");
    assert_eq!(driver.clipboard_text(), None);
}

#[test]
fn hover_underline_linked_inline_box_and_keyboard_shift_selection() {
    let seen_fg: Rc<Cell<Option<[f32; 4]>>> = Rc::new(Cell::new(None));
    let fg_slot = Rc::clone(&seen_fg);
    let runs = vec![
        RichRun::text("See "),
        RichRun::inline_box(24.0, 10.0, 4.0, "formula", move |cx, rect| {
            fg_slot.set(Some(cx.foreground()));
            cx.fill_rect(rect, cx.foreground());
        })
        .link("https://example.org/math"),
        RichRun::text(" next word"),
    ];
    let style = Style::new(Choices::default());
    let mut view: View<()> = rich_text(runs).into();
    view.in_style(&style);
    let mut node = Node::new(view);
    let mut typesetter = Typesetter::default();

    // Unhovered: no underline rectangle emitted.
    let unhovered = render_rich(&mut node, &style, 400.0, 50.0, &mut typesetter, true);
    let thin_before = unhovered
        .iter()
        .filter(|n| matches!(n, NodeData::Rectangle(r) if r.rect.height <= 3.0))
        .count();
    assert_eq!(thin_before, 0);
    assert_eq!(
        seen_fg.get().map(|c| c.map(f32::to_bits)),
        Some(style.accent.color.map(f32::to_bits)),
        "linked inline box must receive link accent color as foreground"
    );

    // Hover over the inline box: underline rectangle appears.
    let ib_pt = {
        let Shown::RichText(rich) = &node.shown else {
            panic!("expected RichText");
        };
        let ib = rich.shown().expect("set").inline_boxes[0];
        (ib.x + ib.width * 0.5, ib.y + ib.height * 0.5)
    };
    {
        let Shown::RichText(rich) = &mut node.shown else {
            panic!("expected RichText");
        };
        let (visual_changed, _) = rich.update_hover(
            Some(ib_pt),
            Place {
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: 50.0,
            },
            node.layout.align,
        );
        assert!(visual_changed);
    }
    let hovered = render_rich(&mut node, &style, 400.0, 50.0, &mut typesetter, true);
    let thin_after = hovered
        .iter()
        .filter(|n| matches!(n, NodeData::Rectangle(r) if r.rect.height <= 3.0))
        .count();
    assert!(
        thin_after >= 1,
        "hovering linked inline box must emit underline"
    );

    // Atomic word select on inline box + Shift+Arrow keyboard extension.
    let Shown::RichText(rich) = &mut node.shown else {
        panic!("expected RichText");
    };
    rich.point(ib_pt, false);
    rich.select_word();
    assert_eq!(rich.selected_text().as_deref(), Some("formula"));

    rich.selection = Some((0, 0));
    assert!(matches!(
        rich.key(&key_event(Keysym::Right, true, true)),
        LabelKey::Changed
    ));
    assert_eq!(rich.selected_text().as_deref(), Some("See"));
    assert!(matches!(
        rich.key(&key_event(Keysym::End, false, true)),
        LabelKey::Changed
    ));
    assert_eq!(
        rich.selected_text().as_deref(),
        Some("See formula next word")
    );
    assert!(matches!(
        rich.key(&key_event(Keysym::Home, false, true)),
        LabelKey::Changed
    ));
    assert_eq!(rich.selected_text(), None);
}

#[test]
fn highlight_only_update_preserves_prepared_doc_and_uniform_glyph_fast_path() {
    let style = Style::new(Choices::default());
    let mut base_view: View<()> = rich_text([
        RichRun::text("Plain "),
        RichRun::text("bold ").bold(),
        RichRun::text("code").code(),
    ])
    .into();
    base_view.in_style(&style);
    let mut node = Node::new(base_view);
    let mut typesetter = Typesetter::default();

    let first_nodes = render_rich(&mut node, &style, 320.0, 60.0, &mut typesetter, true);
    assert!(
        first_nodes
            .iter()
            .any(|item| matches!(item, NodeData::Text(_))),
        "uniform-color rich text must emit glyph runs"
    );
    let doc_ptr_before = match &node.shown {
        Shown::RichText(rich) => rich.doc.plain_text.as_ptr(),
        _ => panic!("expected RichText"),
    };

    let mut next_view: View<()> = rich_text([
        RichRun::text("Plain "),
        RichRun::text("bold ").bold(),
        RichRun::text("code").code(),
    ])
    .highlights(vec![0..5, 6..10], Some(0))
    .into();
    next_view.in_style(&style);
    let crate::view::Kind::RichText(next_spec) = next_view.kind else {
        panic!("expected RichText spec");
    };
    let (layout_changed, drawn_changed) = match &mut node.shown {
        Shown::RichText(rich) => rich.update_spec(*next_spec),
        _ => panic!("expected RichText"),
    };
    assert!(!layout_changed);
    assert!(drawn_changed);
    let doc_ptr_after = match &node.shown {
        Shown::RichText(rich) => rich.doc.plain_text.as_ptr(),
        _ => panic!("expected RichText"),
    };
    assert_eq!(
        doc_ptr_before, doc_ptr_after,
        "highlight-only update must not rebuild PreparedDoc"
    );
}

#[test]
fn inline_box_fresh_closure_preserves_cached_layout_and_swaps_paint_callback() {
    let style = Style::new(Choices::default());
    let calls_a = Rc::new(Cell::new(0usize));
    let calls_b = Rc::new(Cell::new(0usize));

    let make_view = |counter: &Rc<Cell<usize>>| {
        let counter = Rc::clone(counter);
        let mut view: View<()> = rich_text([
            RichRun::text("Formula "),
            RichRun::inline_box(32.0, 12.0, 4.0, "x^2", move |cx, rect| {
                counter.set(counter.get() + 1);
                cx.fill_rect(rect, cx.foreground());
            })
            .link("https://example.org/eq"),
            RichRun::text(" wraps across narrow lines cleanly"),
        ])
        .into();
        view.in_style(&style);
        view
    };

    let mut node = Node::new(make_view(&calls_a));
    let mut typesetter = Typesetter::default();
    let _ = render_rich(&mut node, &style, 140.0, 80.0, &mut typesetter, false);
    assert_eq!(calls_a.get(), 1);

    let (doc_ptr_before, whole_ptr_before, fitted_ptr_before) = match &node.shown {
        Shown::RichText(rich) => (
            rich.doc.plain_text.as_ptr(),
            rich.whole.as_ref().map(|set| set.runs.as_ptr()),
            rich.fitted.as_ref().map(|(_, set)| set.runs.as_ptr()),
        ),
        _ => panic!("expected RichText"),
    };
    assert!(whole_ptr_before.is_some());
    assert!(fitted_ptr_before.is_some());

    let next_view = make_view(&calls_b);
    let crate::view::Kind::RichText(next_spec) = next_view.kind else {
        panic!("expected RichText spec");
    };
    let (layout_changed, drawn_changed) = match &mut node.shown {
        Shown::RichText(rich) => rich.update_spec(*next_spec),
        _ => panic!("expected RichText"),
    };
    assert!(!layout_changed);
    assert!(!drawn_changed);

    let (doc_ptr_after, whole_ptr_after, fitted_ptr_after) = match &node.shown {
        Shown::RichText(rich) => (
            rich.doc.plain_text.as_ptr(),
            rich.whole.as_ref().map(|set| set.runs.as_ptr()),
            rich.fitted.as_ref().map(|(_, set)| set.runs.as_ptr()),
        ),
        _ => panic!("expected RichText"),
    };
    assert_eq!(doc_ptr_before, doc_ptr_after);
    assert_eq!(whole_ptr_before, whole_ptr_after);
    assert_eq!(fitted_ptr_before, fitted_ptr_after);

    let _ = render_rich(&mut node, &style, 140.0, 80.0, &mut typesetter, false);
    assert_eq!(calls_a.get(), 1, "previous paint closure must not run");
    assert_eq!(calls_b.get(), 1, "swapped paint closure must run");

    let mut gone = Vec::new();
    let calls_c = Rc::new(Cell::new(0usize));
    assert!(!node.update(make_view(&calls_c), &mut gone));
    let doc_ptr_via_node = match &node.shown {
        Shown::RichText(rich) => rich.doc.plain_text.as_ptr(),
        _ => panic!("expected RichText"),
    };
    assert_eq!(doc_ptr_before, doc_ptr_via_node);

    let box_a = RichRun::inline_box(32.0, 12.0, 4.0, "x^2", |_, _| {}).link("https://example.org");
    let box_b = RichRun::inline_box(32.0, 12.0, 4.0, "x^2", |_, _| {}).link("https://example.org");
    let box_wider =
        RichRun::inline_box(36.0, 12.0, 4.0, "x^2", |_, _| {}).link("https://example.org");
    let box_link =
        RichRun::inline_box(32.0, 12.0, 4.0, "x^2", |_, _| {}).link("https://example.org/other");
    assert_ne!(box_a, box_b);
    assert!(box_a.segment().layout_eq(box_b.segment()));
    assert!(!box_a.segment().layout_eq(box_wider.segment()));
    assert!(!box_a.segment().layout_eq(box_link.segment()));
    assert!(node.look.ringless);
}

#[test]
fn rich_text_highlights_adapt_contrast_on_accent_surfaces_and_preserve_cards() {
    use meridian_canvas::{Color, Edit};
    use meridian_style::{alpha, contrast_ratio};

    use crate::{WidgetLook, draw::drawn_edits_in_style};

    let composite_over = |fg: Color, bg: Color| -> Color {
        let a = fg[3];
        [
            fg[0] * a + bg[0] * (1.0 - a),
            fg[1] * a + bg[1] * (1.0 - a),
            fg[2] * a + bg[2] * (1.0 - a),
            1.0,
        ]
    };
    let highlight_colors = |edits: &[Edit], surface: Color| -> Vec<Color> {
        edits
            .iter()
            .filter_map(|edit| match edit {
                Edit::Node {
                    node: NodeData::Rectangle(rect),
                    ..
                } if rect.color.map(f32::to_bits) != surface.map(f32::to_bits)
                    && rect.color[3] > 0.0 =>
                {
                    Some(rect.color)
                }
                _ => None,
            })
            .collect()
    };

    for scheme in [Scheme::Dark, Scheme::Light] {
        for preset in meridian_accent::NAMED {
            let style = Style::new(Choices {
                scheme,
                accent: preset.color,
                ..Choices::default()
            });
            let label = format!("{scheme:?} {}", preset.name);
            let highlighted = |bg, fg| -> View<()> {
                crate::overlay![
                    rich_text([RichRun::text("hello world hello")])
                        .highlights(vec![0..5, 12..17], Some(0))
                        .min_size(240.0, 40.0)
                ]
                .background(bg)
                .foreground(fg)
                .into()
            };

            let card_fills = highlight_colors(
                &drawn_edits_in_style(
                    highlighted(theme_paint::CARD, theme_paint::ON_CARD),
                    &style,
                    260.0,
                    60.0,
                ),
                style.card.background,
            );
            assert_eq!(
                card_fills,
                vec![
                    alpha(style.accent.color, 0.42),
                    alpha(style.warning.color, 0.25),
                ],
                "{label}: RichText highlights on CARD must keep default fills"
            );

            let (accent, on_accent) = (style.accent.background, style.accent.foreground);
            let accent_fills = highlight_colors(
                &drawn_edits_in_style(
                    highlighted(theme_paint::ACCENT, theme_paint::ON_ACCENT),
                    &style,
                    260.0,
                    60.0,
                ),
                accent,
            );
            assert_eq!(accent_fills.len(), 2, "{label}: expected active + passive");
            assert_ne!(accent_fills[0], alpha(style.accent.color, 0.42));
            assert_ne!(accent_fills[0], accent_fills[1]);
            let active_bg = composite_over(accent_fills[0], accent);
            let passive_bg = composite_over(accent_fills[1], accent);
            assert!(
                contrast_ratio(on_accent, active_bg) >= 4.5
                    && contrast_ratio(on_accent, passive_bg) >= 4.0,
                "{label}: text over adapted highlights must stay readable"
            );
            assert!(
                contrast_ratio(active_bg, accent) > contrast_ratio(passive_bg, accent)
                    && contrast_ratio(passive_bg, accent) >= 1.25,
                "{label}: active highlight must stand out more than passive against ACCENT"
            );
        }
    }
}
