use std::time::{Duration, Instant};

use meridian_config::groups::{Appearance, Motion, MotionStyle, Submenus};
use meridian_testing::{Session, wait_until};
use meridian_toolkit::{
    Align, Context, Display, Insets, MenuItem, Placed, Side, WidgetInput, WidgetLayout, WidgetLook,
    button, column, empty, menu, menu_at,
    style::{self, Scheme},
    surface::{
        Anchor, Component, KeyboardInteractivity, Layer, LayerOptions, Running, Surface,
        WindowOptions, layer, window,
    },
};

fn run_until(what: &str, mut done: impl FnMut() -> bool) {
    wait_until(what, || {
        crate::looping::turn();
        done()
    });
}

fn turn_for(duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        crate::looping::turn();
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn sample_sections() -> Vec<Vec<MenuItem<Msg>>> {
    vec![vec![
        MenuItem::new("Open", Msg::Pick("open")),
        MenuItem::submenu(
            "Export",
            [vec![
                MenuItem::new("Export as Portable Document Format (PDF)", Msg::Pick("pdf")),
                MenuItem::new("Export as Scalable Vector Graphics (SVG)", Msg::Pick("svg")),
                MenuItem::submenu(
                    "More Formats",
                    [vec![
                        MenuItem::new("Tiny", Msg::Pick("tiny")),
                        MenuItem::new("Another Deep Format Option", Msg::Pick("deep")),
                    ]],
                ),
                MenuItem::new("Export Raw Archive", Msg::Pick("raw")),
                MenuItem::new("Export Plain Text", Msg::Pick("txt")),
                MenuItem::new("Export Markdown", Msg::Pick("md")),
            ]],
        ),
        MenuItem::submenu("Tiny Sub", [vec![MenuItem::new("One", Msg::Pick("one"))]]),
        MenuItem::new("Close", Msg::Pick("close")),
    ]]
}

fn tall_sections() -> Vec<Vec<MenuItem<Msg>>> {
    let mut items: Vec<MenuItem<Msg>> = (1..=35)
        .map(|i| MenuItem::new(format!("Tall Root Item {i:02}"), Msg::Pick("tall-root")))
        .collect();
    let sub: Vec<MenuItem<Msg>> = (1..=30)
        .map(|i| MenuItem::new(format!("Tall Sub Item {i:02}"), Msg::Pick("tall-sub")))
        .collect();
    items.push(MenuItem::submenu("Bottom Submenu", [sub]));
    vec![items]
}

#[derive(Clone)]
enum Msg {
    Pick(&'static str),
    Placed(&'static str, Placed),
    ToggleBar,
    ToggleTall,
    OpenCtx(Option<(f32, f32)>),
}

struct InlineMenuProbe {
    bar_open: bool,
    tall_open: bool,
    ctx_at: Option<(f32, f32)>,
    placed: Vec<(&'static str, Placed)>,
    picked: Vec<&'static str>,
}

impl Component for InlineMenuProbe {
    type Message = Msg;

    fn update(&mut self, msg: Msg) {
        match msg {
            Msg::Pick(s) => {
                self.picked.push(s);
                self.bar_open = false;
                self.tall_open = false;
                self.ctx_at = None;
            }
            Msg::Placed(tag, p) => self.placed.push((tag, p)),
            Msg::ToggleBar => {
                self.bar_open = !self.bar_open;
                self.tall_open = false;
            }
            Msg::ToggleTall => {
                self.tall_open = !self.tall_open;
                self.bar_open = false;
            }
            Msg::OpenCtx(at) => self.ctx_at = at,
        }
    }

    fn choices(&self, session: style::Choices) -> style::Choices {
        style::Choices {
            scheme: Scheme::Dark,
            inline_submenus: true,
            ..session
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
        let mut mid_btn = button("Edit")
            .on_press(Msg::ToggleBar)
            .align(Align::Start, Align::Center);
        if self.bar_open {
            mid_btn = mid_btn
                .popover(Side::Bottom, menu(sample_sections()))
                .popover_offset(0.0, 6.0)
                .on_popover_placed(|p| Msg::Placed("bar-mid", p))
                .on_popover_dismissed(Msg::ToggleBar);
        }
        let mut tall_btn = button("Tall")
            .on_press(Msg::ToggleTall)
            .align(Align::Start, Align::Center);
        if self.tall_open {
            tall_btn = tall_btn
                .popover(Side::Bottom, menu(tall_sections()))
                .popover_align(Align::Start)
                .popover_offset(0.0, 6.0)
                .on_popover_placed(|p| Msg::Placed("bar-tall", p))
                .on_popover_dismissed(Msg::ToggleTall);
        }
        let bar_row = meridian_toolkit::row![empty().min_size(240.0, 1.0), mid_btn, tall_btn]
            .spacing(16.0)
            .margin(Insets::all(4.0));
        let bar = layer(
            "bar",
            LayerOptions::new()
                .layer(Layer::Top)
                .anchor(Anchor::Top | Anchor::Left | Anchor::Right)
                .size(0, 36)
                .exclusive_zone(36)
                .keyboard(KeyboardInteractivity::OnDemand)
                .namespace("probe-bar"),
            meridian_toolkit::overlay![bar_row].background([0.15, 0.18, 0.28, 1.0]),
        );

        let right_btn = button("Menu Right")
            .popover_on_press(Side::Bottom, menu(sample_sections()), None)
            .on_popover_placed(|p| Msg::Placed("win-right", p));
        let top_row =
            meridian_toolkit::row![empty().expand_width(), right_btn].margin(Insets::all(12.0));
        let ctx_layer = self.ctx_at.map(|at| {
            menu_at(at, true, menu(sample_sections()), Msg::OpenCtx(None))
                .on_popover_placed(|p| Msg::Placed("ctx", p))
        });
        let win = window(
            "main",
            WindowOptions::new().size(700, 500),
            meridian_toolkit::overlay![
                column![
                    top_row,
                    empty().expand().background([0.12, 0.20, 0.16, 1.0]),
                ],
                ..ctx_layer,
            ],
        );
        vec![bar, win]
    }
}

fn placed_for(app: &Running<InlineMenuProbe>, tag: &str) -> Vec<Placed> {
    app.with(|comp| {
        comp.placed
            .iter()
            .filter(|(t, _)| *t == tag)
            .map(|(_, p)| *p)
            .collect()
    })
}

fn assert_bar_and_window_menus_pinned(
    compositor: &meridian_testing::Compositor,
    app: &Running<InlineMenuProbe>,
    window_right: i32,
    window_top: i32,
) {
    // 1. Middle bar button (default Align::Center): left edge stays pinned
    // across Root -> Export (wider) -> Back instead of jumping 105 px left.
    compositor.click(280, 18);
    run_until("bar root placed", || !placed_for(app, "bar-mid").is_empty());
    compositor.tap("Down");
    compositor.tap("Return");
    run_until("bar export placed", || {
        placed_for(app, "bar-mid").len() >= 2
    });
    compositor.tap("Left");
    run_until("bar back placed", || placed_for(app, "bar-mid").len() >= 3);
    let bar_places = placed_for(app, "bar-mid");
    assert!(
        (bar_places[1].x - bar_places[0].x).abs() <= 1.0,
        "bar menu left edge jumped on wider inline submenu: {bar_places:?}"
    );
    assert_eq!(
        bar_places[2], bar_places[0],
        "bar menu must return to exact root placement"
    );
    compositor.tap("Escape");
    turn_for(Duration::from_millis(80));

    // 2. Right-edge window button: right edge stays pinned across
    // Root -> Export -> More Formats instead of toggling Center <-> End.
    compositor.click(window_right - 55, window_top + 28);
    run_until("right root placed", || {
        !placed_for(app, "win-right").is_empty()
    });
    compositor.tap("Down");
    compositor.tap("Return");
    run_until("right export placed", || {
        placed_for(app, "win-right").len() >= 2
    });
    compositor.tap("Down");
    compositor.tap("Down");
    compositor.tap("Down");
    compositor.tap("Return");
    run_until("right nested placed", || {
        placed_for(app, "win-right").len() >= 3
    });
    let right_places = placed_for(app, "win-right");
    let root_right = right_places[0].x + right_places[0].width;
    let sub_right = right_places[1].x + right_places[1].width;
    let nested_right = right_places[2].x + right_places[2].width;
    assert!(
        (sub_right - root_right).abs() <= 1.0 && (nested_right - root_right).abs() <= 1.0,
        "right-edge menu right edge shifted across inline submenu pages: {right_places:?}"
    );
    compositor.tap("Escape");
    turn_for(Duration::from_millis(80));
}

fn assert_context_menus_do_not_flip(
    compositor: &meridian_testing::Compositor,
    app: &Running<InlineMenuProbe>,
) {
    let sender = app.sender();

    // 3. Context menu opened near right/bottom of window (local 550, 360):
    // opening wider/taller Export must not flip across the cursor by 300+ px.
    sender.send(Msg::OpenCtx(Some((550.0, 360.0))));
    run_until("ctx root placed", || !placed_for(app, "ctx").is_empty());
    compositor.tap("Down");
    compositor.tap("Return");
    run_until("ctx export placed", || placed_for(app, "ctx").len() >= 2);
    compositor.tap("Left");
    run_until("ctx back placed", || placed_for(app, "ctx").len() >= 3);
    let ctx_places = placed_for(app, "ctx");
    let root_bottom = ctx_places[0].y + ctx_places[0].height;
    let sub_bottom = ctx_places[1].y + ctx_places[1].height;
    assert!(
        (ctx_places[1].x - ctx_places[0].x).abs() <= 60.0
            && ctx_places[1].x + ctx_places[1].width > 0.0,
        "context menu flipped horizontally across cursor on inline submenu: {ctx_places:?}"
    );
    assert!(
        (sub_bottom - root_bottom).abs() <= 1.0,
        "context menu bottom edge drifted on inline submenu: {ctx_places:?}"
    );
    assert_eq!(
        ctx_places[2], ctx_places[0],
        "context menu must restore exact root rect"
    );

    // 4. Context menu opened below cursor near lower-middle (local 350, 350):
    // wider/taller Export must not flip from below cursor to above cursor.
    sender.send(Msg::OpenCtx(None));
    turn_for(Duration::from_millis(80));
    let before_low = placed_for(app, "ctx").len();
    sender.send(Msg::OpenCtx(Some((350.0, 350.0))));
    run_until("low ctx root placed", || {
        placed_for(app, "ctx").len() > before_low
    });
    compositor.tap("Down");
    compositor.tap("Return");
    run_until("low ctx export placed", || {
        placed_for(app, "ctx").len() >= before_low + 2
    });
    let low_places = &placed_for(app, "ctx")[before_low..];
    assert!(
        (low_places[1].y - low_places[0].y).abs() <= 40.0,
        "downward context menu flipped above cursor on taller inline submenu: {low_places:?}"
    );
    sender.send(Msg::OpenCtx(None));
    turn_for(Duration::from_millis(80));
}

fn assert_tall_scrolled_submenu_resets_to_top(
    compositor: &meridian_testing::Compositor,
    app: &Running<InlineMenuProbe>,
) {
    // 5. Tall scrolled bar menu aligned to Start: opening Bottom Submenu keeps
    // Start alignment and resets scroll to top so clicking below the header picks it.
    compositor.click(342, 18);
    run_until("tall root placed", || {
        !placed_for(app, "bar-tall").is_empty()
    });
    compositor.move_pointer(390, 200);
    for _ in 0..45 {
        compositor.scroll(0.0, 1.0);
    }
    turn_for(Duration::from_millis(200));
    compositor.click(390, 660);
    turn_for(Duration::from_millis(120));
    compositor.click(390, 102);
    run_until("tall sub item picked from top", || {
        app.with(|comp| comp.picked.contains(&"tall-sub"))
    });
    let tall_places = placed_for(app, "bar-tall");
    assert!(
        tall_places[0].x.abs() <= 1.0,
        "Start-aligned bar menu must sit flush under its button: {tall_places:?}"
    );
}

#[test]
fn inline_submenu_keeps_context_menu_and_anchored_popups_pinned_without_flipping() {
    let session = Session::builder()
        .size(1000, 700)
        .dark()
        .config(|a: &mut Appearance| {
            a.submenus = Submenus::Inline;
        })
        .config(|m: &mut Motion| {
            m.style = MotionStyle::MagneticFan;
        })
        .start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).unwrap();
        let app = Running::new(&display, |_| InlineMenuProbe {
            bar_open: false,
            tall_open: false,
            ctx_at: None,
            placed: Vec::new(),
            picked: Vec::new(),
        });
        run_until("window mapped", || !compositor.windows().is_empty());
        let id = compositor.windows()[0].id;
        compositor.move_window(id, 150, 100);
        turn_for(Duration::from_millis(100));
        let at = compositor.window(id);

        assert_bar_and_window_menus_pinned(compositor, &app, at.x + at.width, at.y);
        assert_context_menus_do_not_flip(compositor, &app);
        assert_tall_scrolled_submenu_resets_to_top(compositor, &app);
    })
    .unwrap();
}
