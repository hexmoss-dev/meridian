use std::time::{Duration, Instant};

use meridian_testing::{Session, wait_until};
use meridian_toolkit::{
    Align, Context, Display, Paint, Side, View, WidgetLayout, WidgetLook, column, empty, overlay,
    style::{self, Scheme, Tier},
    surface::{
        Anchor, Component, Glass, KeyboardInteractivity, Layer, LayerOptions, Locking, Running,
        SessionLock, Surface, WidgetMaterial, WindowOptions, layer, lock_surface, window,
    },
};

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const MID_GRAY: [f32; 4] = [0.55, 0.55, 0.55, 1.0];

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
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn is_dark_ink([r, g, b]: [u8; 3]) -> bool {
    r <= 0x38 && g <= 0x38 && b <= 0x38
}

fn is_white_ink([r, g, b]: [u8; 3]) -> bool {
    r >= 0xDE && g >= 0xDE && b >= 0xDE
}

fn is_light_opaque_ink([r, g, b]: [u8; 3]) -> bool {
    r >= 0xD0 && g >= 0xD0 && b >= 0xD0
}

#[derive(Clone)]
enum CardMsg {
    Backdrop([f32; 4]),
    Glass(bool),
}

struct DynamicCard {
    backdrop: [f32; 4],
    glass: bool,
}

impl Component for DynamicCard {
    type Message = CardMsg;

    fn update(&mut self, message: CardMsg) {
        match message {
            CardMsg::Backdrop(color) => self.backdrop = color,
            CardMsg::Glass(glass) => self.glass = glass,
        }
    }

    fn choices(&self, session: style::Choices) -> style::Choices {
        style::Choices {
            scheme: Scheme::Dark,
            glass: self.glass,
            ..session
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<CardMsg>> {
        let swatch = empty()
            .min_size(40.0, 40.0)
            .background(Paint::Foreground(1.0))
            .align(Align::Center, Align::Center);
        let card = overlay![swatch]
            .min_size(240.0, 160.0)
            .radius(20.0)
            .adaptive_bar();
        vec![
            layer(
                "backdrop",
                LayerOptions::new()
                    .layer(Layer::Background)
                    .anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right)
                    .exclusive_zone(-1)
                    .namespace("test-backdrop"),
                empty().background(self.backdrop),
            ),
            layer(
                "card",
                LayerOptions::new()
                    .layer(Layer::Overlay)
                    .anchor(Anchor::Top | Anchor::Left)
                    .margins([40, 0, 0, 40])
                    .keyboard(KeyboardInteractivity::None)
                    .namespace("test-card"),
                card,
            ),
        ]
    }
}

#[test]
fn dynamic_shell_glass_adapts_ink_to_backdrop_and_reverts_when_glass_disabled() {
    let session = Session::builder().dark().glass().start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).unwrap();
        let app = Running::new(&display, |_| DynamicCard {
            backdrop: WHITE,
            glass: true,
        });
        let sender = app.sender();
        // Swatch center inside the 240x160 card at (40, 40).
        let swatch = || compositor.screenshot().pixel(160, 120);

        run_until(
            "dark theme glass flips ink dark over bright white backdrop",
            || is_dark_ink(swatch()),
        );

        // Mid-gray (~140/255) sits inside the 123..=157 hysteresis band and must
        // hold dark ink without flickering back to white.
        sender.send(CardMsg::Backdrop(MID_GRAY));
        turn_for(Duration::from_millis(250));
        compositor.settle();
        assert!(
            is_dark_ink(swatch()),
            "hysteresis must hold dark ink inside 123..=157, got {:02x?}",
            swatch()
        );

        // Switching to a pure black backdrop flips ink back to white.
        sender.send(CardMsg::Backdrop(BLACK));
        run_until("glass flips ink white over dark backdrop", || {
            is_white_ink(swatch())
        });

        // Mid-gray from white ink must hold white ink without flickering.
        sender.send(CardMsg::Backdrop(MID_GRAY));
        turn_for(Duration::from_millis(250));
        compositor.settle();
        assert!(
            is_white_ink(swatch()),
            "hysteresis must hold white ink inside 123..=157, got {:02x?}",
            swatch()
        );

        // Flip dark again over white, then turn glass off: opaque Dark theme
        // must immediately restore light foreground ink.
        sender.send(CardMsg::Backdrop(WHITE));
        run_until(
            "glass flips ink dark over white before disabling glass",
            || is_dark_ink(swatch()),
        );
        sender.send(CardMsg::Glass(false));
        run_until("disabling glass reverts to static dark opaque ink", || {
            is_light_opaque_ink(swatch())
        });
    })
    .unwrap();
}

struct SplitBarAndPopup;

impl Component for SplitBarAndPopup {
    type Message = ();

    fn update(&mut self, (): ()) {}

    fn choices(&self, session: style::Choices) -> style::Choices {
        style::Choices {
            scheme: Scheme::Dark,
            glass: true,
            ..session
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<()>> {
        let backdrop: View<()> = column![
            empty().min_size(0.0, 80.0).expand_width().background(BLACK),
            empty().expand().background(WHITE),
        ]
        .into();
        let popup_swatch = empty()
            .min_size(40.0, 40.0)
            .background(Paint::Foreground(1.0))
            .align(Align::Center, Align::Center);
        let popup_card = overlay![popup_swatch]
            .min_size(240.0, 140.0)
            .radius(20.0)
            .adaptive_bar();
        let bar_swatch = empty()
            .min_size(32.0, 24.0)
            .background(Paint::Foreground(1.0))
            .align(Align::Center, Align::Center);
        let anchor = overlay![bar_swatch]
            .min_size(240.0, 40.0)
            .adaptive_bar()
            .popover(Side::Bottom, popup_card)
            .popover_offset(0.0, 60.0);
        vec![
            layer(
                "split-backdrop",
                LayerOptions::new()
                    .layer(Layer::Background)
                    .anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right)
                    .exclusive_zone(-1)
                    .namespace("test-split"),
                backdrop,
            ),
            layer(
                "top-bar",
                LayerOptions::new()
                    .layer(Layer::Top)
                    .anchor(Anchor::Top | Anchor::Left)
                    .margins([10, 0, 0, 120])
                    .keyboard(KeyboardInteractivity::None)
                    .namespace("test-bar"),
                anchor,
            ),
        ]
    }
}

#[test]
fn shell_popup_adapts_glass_polarity_independently_of_parent_bar() {
    let session = Session::builder().dark().glass().start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).unwrap();
        let _app = Running::new(&display, |_| SplitBarAndPopup);
        // Bar sits at x=120..360, y=10..50 (over black top band); swatch center at (240, 30).
        // Popup drops 60 px below bar bottom -> y=110..250 (over white band); swatch center at (240, 180).
        run_until(
            "parent bar keeps white ink while popup over white backdrop flips to dark ink",
            || {
                let shot = compositor.screenshot();
                is_white_ink(shot.pixel(240, 30)) && is_dark_ink(shot.pixel(240, 180))
            },
        );
    })
    .unwrap();
}

struct IntraCanvasGlass;

impl Component for IntraCanvasGlass {
    type Message = ();

    fn update(&mut self, (): ()) {}

    fn choices(&self, session: style::Choices) -> style::Choices {
        style::Choices {
            scheme: Scheme::Dark,
            glass: true,
            ..session
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<()>> {
        let swatch = empty()
            .min_size(40.0, 40.0)
            .background(Paint::Foreground(1.0))
            .align(Align::Center, Align::Center);
        let card = overlay![swatch]
            .min_size(240.0, 160.0)
            .radius(20.0)
            .adaptive_bar()
            .align(Align::Center, Align::Center);
        // Bright intra-canvas backdrop drawn under the glass card (matching Lock
        // Screen wallpaper / Screenshot frozen image / Polkit scrim structure).
        let canvas = overlay![empty().background(WHITE), card];
        vec![
            layer(
                "dark-under",
                LayerOptions::new()
                    .layer(Layer::Background)
                    .anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right)
                    .exclusive_zone(-1)
                    .namespace("test-dark-under"),
                empty().background(BLACK),
            ),
            layer(
                "intra-canvas",
                LayerOptions::new()
                    .layer(Layer::Overlay)
                    .anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right)
                    .exclusive_zone(-1)
                    .keyboard(KeyboardInteractivity::None)
                    .namespace("test-intra-canvas"),
                canvas,
            ),
        ]
    }
}

#[test]
fn intra_canvas_backdrop_is_gauged_for_shell_glass_overlay() {
    let session = Session::builder().dark().glass().start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).unwrap();
        let _app = Running::new(&display, |_| IntraCanvasGlass);
        let output = &compositor.outputs()[0];
        let (cx, cy) = (output.width / 2, output.height / 2);
        run_until(
            "intra-canvas white backdrop flips shell glass card to dark ink",
            || is_dark_ink(compositor.screenshot().pixel(cx, cy)),
        );
    })
    .unwrap();
}

struct FloatingAppGlass;

impl Component for FloatingAppGlass {
    type Message = ();

    fn update(&mut self, (): ()) {}

    fn choices(&self, session: style::Choices) -> style::Choices {
        style::Choices {
            scheme: Scheme::Dark,
            app: true,
            glass: true,
            glass_apps: true,
            ..session
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<()>> {
        let swatch = empty()
            .min_size(40.0, 40.0)
            .background(Paint::styled(|style| {
                Paint::Color(style.app_glass_surface(Tier::Bar).foreground)
            }))
            .align(Align::Center, Align::Center);
        let pill = overlay![swatch]
            .min_size(200.0, 80.0)
            .radius(16.0)
            .glass(Glass::frosted(
                3,
                meridian_toolkit::canvas::Contrast::Adaptive,
            ))
            .align(Align::Center, Align::End);
        let page = overlay![
            empty()
                .min_size(360.0, 140.0)
                .background(WHITE)
                .align(Align::Center, Align::End),
            pill,
        ];
        vec![window(
            "app-glass",
            WindowOptions::new().size(400, 300),
            page,
        )]
    }
}

#[test]
fn app_window_floating_glass_adapts_ink_while_keeping_window_theme() {
    let session = Session::builder().dark().glass().start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).unwrap();
        let _app = Running::new(&display, |_| FloatingAppGlass);
        run_until("app window opens", || !compositor.windows().is_empty());
        let id = compositor.windows()[0].id;
        compositor.move_window(id, 40, 40);
        // Window sits at (40, 40), size 400x300:
        // - top ground at (80, 70) must remain dark-theme window background
        // - bottom floating pill center at (240, 300) over white media must flip to dark ink
        run_until(
            "floating app glass adapts ink dark over white content while window stays dark",
            || {
                let shot = compositor.screenshot();
                let ground = shot.pixel(80, 70);
                let pill_ink = shot.pixel(240, 300);
                ground[0] <= 0x38 && ground[1] <= 0x38 && ground[2] <= 0x38 && is_dark_ink(pill_ink)
            },
        );
    })
    .unwrap();
}

#[derive(Clone)]
enum LockMsg {
    Locked(Locking),
    Glass(bool),
    Hidden(bool),
    DropSurface,
    Unlock,
}

struct GlassLock {
    lock: SessionLock,
    output: String,
    glass: bool,
    hidden: bool,
    show_surface: bool,
    finished: bool,
}

impl Component for GlassLock {
    type Message = LockMsg;

    fn update(&mut self, message: LockMsg) {
        match message {
            LockMsg::Locked(Locking::Finished) => self.finished = true,
            LockMsg::Locked(Locking::Locked) => {}
            LockMsg::Glass(glass) => self.glass = glass,
            LockMsg::Hidden(hidden) => self.hidden = hidden,
            LockMsg::DropSurface => self.show_surface = false,
            LockMsg::Unlock => self.lock.unlock(),
        }
    }

    fn choices(&self, session: style::Choices) -> style::Choices {
        style::Choices {
            scheme: Scheme::Dark,
            glass: self.glass,
            ..session
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<LockMsg>> {
        if !self.show_surface {
            return Vec::new();
        }
        let swatch = empty()
            .min_size(40.0, 40.0)
            .background(Paint::Foreground(1.0))
            .align(Align::Center, Align::Center);
        let card = overlay![swatch]
            .min_size(240.0, 160.0)
            .radius(20.0)
            .adaptive_bar()
            .align(Align::Center, Align::Center);
        let content = overlay![empty().background(WHITE), card];
        vec![lock_surface(&self.lock, &self.output, content).hidden(self.hidden)]
    }
}

#[test]
fn lock_surface_with_adaptive_glass_never_commits_null_buffer() {
    let session = Session::builder().dark().glass().start();
    let compositor = session.compositor();
    let output_name = compositor.outputs()[0].name.clone();
    let (cx, cy) = (
        compositor.outputs()[0].width / 2,
        compositor.outputs()[0].height / 2,
    );
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).unwrap();
        let lost = std::rc::Rc::new(std::cell::Cell::new(false));
        let mark_lost = std::rc::Rc::clone(&lost);
        display.on_lost(move || mark_lost.set(true));
        let app = Running::new(&display, |sender| GlassLock {
            lock: SessionLock::new(&display, &sender, LockMsg::Locked),
            output: output_name.clone(),
            glass: true,
            hidden: false,
            show_surface: true,
            finished: false,
        });
        let sender = app.sender();

        let assert_clean = |step: &str| {
            if let Some(error) = display.connection().protocol_error() {
                panic!("unexpected Wayland protocol error after {step}: {error}");
            }
        };

        // Real lock surface with adaptive glass over solid white backdrop must
        // lock cleanly and adapt ink to dark without triggering NullBuffer.
        run_until(
            "session locks cleanly with dark ink over white lock screen",
            || {
                app.with(|state| state.lock.locked() && !state.finished)
                    && is_dark_ink(compositor.screenshot().pixel(cx, cy))
            },
        );
        assert_clean("initial lock");

        // Toggling hidden and glass on an active lock surface must never emit
        // Edit::Root(None) or a bare null-buffer commit.
        sender.send(LockMsg::Hidden(true));
        turn_for(Duration::from_millis(80));
        assert_clean("hide");
        sender.send(LockMsg::Glass(false));
        turn_for(Duration::from_millis(80));
        assert_clean("disable glass");
        sender.send(LockMsg::Hidden(false));
        sender.send(LockMsg::Glass(true));
        turn_for(Duration::from_millis(80));
        assert_clean("restore glass");

        // Retiring the lock surface before unlocking must not commit null buffer.
        sender.send(LockMsg::DropSurface);
        turn_for(Duration::from_millis(80));
        assert_clean("retire");
        assert!(
            !lost.get() && app.with(|state| state.lock.locked() && !state.finished),
            "lock surface must remain alive without protocol errors across hide/glass/retire"
        );
        sender.send(LockMsg::Unlock);
        run_until("session unlocks cleanly", || {
            app.with(|state| !state.lock.locked())
        });
        assert_clean("unlock");
        assert!(!lost.get());
        compositor.settle();
        let pixel = compositor.screenshot().pixel(cx, cy);
        assert!(
            !(pixel[0] > 180 && pixel[1] < 40 && pixel[2] < 40),
            "compositor must not be stuck on fail-closed red lock screen, got {pixel:?}"
        );
    })
    .unwrap();
}
