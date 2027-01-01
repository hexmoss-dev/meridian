use std::{
    num::NonZeroU32,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use meridian_testing::{Fake, Session, wait_until};
use meridian_toolkit::{
    Context, Display,
    canvas::{Edit, NodeData, NodeId, Rect, Rectangle},
    label,
    surface::{
        Anchor, Component, Layer, LayerOptions, LayerSurface, Running, Surface, WindowOptions,
        window,
    },
};

fn run_until(what: &str, mut done: impl FnMut() -> bool) {
    wait_until(what, || {
        crate::looping::turn();
        done()
    });
}

#[test]
fn a_layer_surface_shows_its_canvas() {
    let session = Session::start();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(session.compositor().connect()).unwrap();
        let surface = LayerSurface::new(
            &display,
            &LayerOptions::new()
                .layer(Layer::Overlay)
                .anchor(Anchor::Top | Anchor::Left)
                .size(120, 80)
                .namespace("test"),
        );
        run_until("configured", || surface.size().is_some());
        assert_eq!(surface.size(), Some((120, 80)));
        let id = NodeId(NonZeroU32::new(1).unwrap());
        surface.edit(&[
            Edit::Size {
                width: 120,
                height: 80,
            },
            Edit::Node {
                id,
                node: NodeData::Rectangle(Rectangle {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 120.0,
                        height: 80.0,
                    },
                    radii: [0.0; 4],
                    color: [1.0, 0.0, 0.0, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            Edit::Root(Some(id)),
        ]);
        run_until("the canvas shown", || {
            session.compositor().screenshot().pixel(60, 40) == [0xFF, 0, 0]
        });
        drop(surface);
        display.roundtrip();
        run_until("the surface gone", || {
            session.compositor().screenshot().pixel(60, 40) != [0xFF, 0, 0]
        });
    })
    .unwrap();
}

#[test]
fn a_display_tells_when_the_compositor_is_gone() {
    let session = Session::start();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(session.compositor().connect()).unwrap();
        let lost = std::rc::Rc::new(std::cell::Cell::new(0));
        let told = std::rc::Rc::clone(&lost);
        display.on_lost(move || told.set(told.get() + 1));
        display.roundtrip();
        assert_eq!(lost.get(), 0);
        session.compositor().quit();
        run_until("the compositor gone", || lost.get() > 0);
        assert_eq!(lost.get(), 1);
        display.flush();
        display.roundtrip();
        assert_eq!(lost.get(), 1);
    })
    .unwrap();
}

#[test]
fn a_display_tells_when_roundtrip_finds_the_compositor_gone() {
    let session = Session::start();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(session.compositor().connect()).unwrap();
        let lost = std::rc::Rc::new(std::cell::Cell::new(0));
        let told = std::rc::Rc::clone(&lost);
        display.on_lost(move || told.set(told.get() + 1));
        session.compositor().quit();
        display.roundtrip();
        assert_eq!(lost.get(), 1);
        display.flush();
        assert_eq!(lost.get(), 1);
    })
    .unwrap();
}

#[test]
fn a_display_tells_when_a_touchscreen_comes_and_goes() {
    let session = Session::start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).unwrap();
        let told = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let heard = std::rc::Rc::clone(&told);
        display.on_touchscreen(move |there| heard.borrow_mut().push(there));
        assert!(!display.touchscreen());
        compositor.fake(Fake::Touchscreen(true));
        run_until("the touchscreen", || display.touchscreen());
        compositor.fake(Fake::Touchscreen(false));
        run_until("no touchscreen", || !display.touchscreen());
        assert_eq!(*told.borrow(), [true, false]);
    })
    .unwrap();
}

struct ExportWindow {
    shown: bool,
}

impl Component for ExportWindow {
    type Message = bool;

    fn update(&mut self, shown: bool) {
        self.shown = shown;
    }

    fn view(&self, _: &Context) -> Vec<Surface<bool>> {
        if !self.shown {
            return Vec::new();
        }
        vec![window("main", WindowOptions::default(), label("Export"))]
    }
}

#[test]
fn exporting_a_destroyed_surface_returns_none() {
    let session = Session::start();
    crate::looping::on_loop(|| {
        let display =
            Display::from_socket(session.compositor().connect()).expect("the session's display");
        let running = Running::new(&display, |_| ExportWindow { shown: true });
        run_until("the window created", || {
            running.wl_surface("main").is_some() && !session.compositor().windows().is_empty()
        });
        let surface = running.wl_surface("main").expect("the window surface");
        let live = display.export(&surface);
        assert!(
            live.as_ref()
                .is_some_and(|exported| !exported.handle().is_empty()),
            "a live toplevel surface exports a non-empty handle"
        );
        drop(live);

        running.sender().send(false);
        run_until("the window destroyed", || {
            session.compositor().windows().is_empty()
        });
        display.roundtrip();

        let timed_out = AtomicBool::new(false);
        let (done_tx, done_rx) = mpsc::channel();
        let compositor = session.compositor();
        let timed_out_ref = &timed_out;
        let exported = std::thread::scope(|scope| {
            scope.spawn(move || {
                if done_rx.recv_timeout(Duration::from_secs(2)).is_err() {
                    timed_out_ref.store(true, Ordering::Relaxed);
                    compositor.quit();
                }
            });
            let exported = display.export(&surface);
            let _ = done_tx.send(());
            exported
        });
        assert!(
            !timed_out.load(Ordering::Relaxed),
            "exporting a destroyed surface must return without blocking"
        );
        assert!(exported.is_none());
    })
    .expect("the thread's own loop");
}

#[derive(Clone)]
enum ResizeMsg {
    Main(u32, u32),
    Tool(u32, u32),
    Close,
}

struct LiveResizeComponent {
    sender: meridian_toolkit::Sender<ResizeMsg>,
    closed: bool,
}

impl Component for LiveResizeComponent {
    type Message = ResizeMsg;

    fn update(&mut self, msg: ResizeMsg) {
        match msg {
            ResizeMsg::Main(w, h) => self.sender.resize(w, h),
            ResizeMsg::Tool(w, h) => self.sender.resize_window("tool", w, h),
            ResizeMsg::Close => self.closed = true,
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<ResizeMsg>> {
        if self.closed {
            return Vec::new();
        }
        vec![
            window(
                "main",
                WindowOptions::new()
                    .title("ResizeMain")
                    .size(420, 320)
                    .min_size(320, 240),
                label("Main"),
            ),
            window(
                "tool",
                WindowOptions::new()
                    .title("ResizeTool")
                    .size(300, 220)
                    .min_size(240, 180)
                    .max_size(600, 480),
                label("Tool"),
            ),
        ]
    }
}

fn verify_constrained_resize_cycle(
    compositor: &meridian_testing::Compositor,
    display: &Display,
    running: &Running<LiveResizeComponent>,
    window_id: meridian_testing::WindowId,
    set_state: impl Fn(&meridian_testing::Compositor, meridian_testing::WindowId, bool),
    is_active: impl Fn(&meridian_testing::WindowInfo) -> bool,
    restored_target: (u32, u32),
) {
    set_state(compositor, window_id, true);
    run_until("window enters constrained state", || {
        let info = compositor.window(window_id);
        is_active(&info) && info.width > 600
    });
    let constrained = compositor.window(window_id);
    let constrained_dims = (constrained.width, constrained.height);
    running.sender().send(ResizeMsg::Main(400, 300));
    for _ in 0..5 {
        crate::looping::turn();
        display.roundtrip();
    }
    let after = compositor.window(window_id);
    assert!(is_active(&after));
    assert_eq!((after.width, after.height), constrained_dims);

    set_state(compositor, window_id, false);
    run_until("window exits constrained state", || {
        let info = compositor.window(window_id);
        !is_active(&info) && (info.width, info.height) != constrained_dims
    });
    running
        .sender()
        .send(ResizeMsg::Main(restored_target.0, restored_target.1));
    run_until("window resizes after exiting constrained state", || {
        let info = compositor.window(window_id);
        (info.width, info.height)
            == (
                restored_target.0.cast_signed(),
                restored_target.1.cast_signed(),
            )
    });
}

#[test]
fn sender_resize_resizes_live_toplevels_clamps_limits_and_skips_maximized_state() {
    let session = Session::start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).expect("session display");
        let running = Running::new(&display, |sender| LiveResizeComponent {
            sender,
            closed: false,
        });

        run_until("both windows mapped", || {
            compositor.windows().iter().any(|w| w.title == "ResizeMain")
                && compositor.windows().iter().any(|w| w.title == "ResizeTool")
        });

        let main_id = compositor
            .windows()
            .into_iter()
            .find(|w| w.title == "ResizeMain")
            .expect("ResizeMain")
            .id;
        let tool_id = compositor
            .windows()
            .into_iter()
            .find(|w| w.title == "ResizeTool")
            .expect("ResizeTool")
            .id;

        run_until("initial main size committed", || {
            let info = compositor.window(main_id);
            (info.width, info.height) == (420, 320)
        });

        running.sender().send(ResizeMsg::Main(600, 440));
        run_until("main resized to 600x440", || {
            let info = compositor.window(main_id);
            (info.width, info.height) == (600, 440)
        });

        running.sender().send(ResizeMsg::Main(200, 100));
        run_until("main clamped to min 320x240", || {
            let info = compositor.window(main_id);
            (info.width, info.height) == (320, 240)
        });

        running.sender().send(ResizeMsg::Tool(1200, 100));
        run_until("tool clamped to 600x180", || {
            let info = compositor.window(tool_id);
            (info.width, info.height) == (600, 180)
        });
        assert_eq!(
            (
                compositor.window(main_id).width,
                compositor.window(main_id).height
            ),
            (320, 240)
        );

        compositor.focus(tool_id);
        run_until("tool focused", || compositor.window(tool_id).focused);
        compositor.focus(main_id);
        run_until("main refocused", || compositor.window(main_id).focused);
        display.roundtrip();
        assert_eq!(
            (
                compositor.window(main_id).width,
                compositor.window(main_id).height
            ),
            (320, 240)
        );

        verify_constrained_resize_cycle(
            compositor,
            &display,
            &running,
            main_id,
            meridian_testing::Compositor::maximize,
            |info| info.maximized,
            (500, 360),
        );
        verify_constrained_resize_cycle(
            compositor,
            &display,
            &running,
            main_id,
            meridian_testing::Compositor::fullscreen,
            |info| info.fullscreen,
            (480, 340),
        );

        running.sender().send(ResizeMsg::Close);
        run_until("windows closed", || compositor.windows().is_empty());
    })
    .expect("the thread's own loop");
}

#[derive(Clone)]
enum ConstrainedResizeMsg {
    Geometry(meridian_toolkit::WindowGeometry),
    ShowExpanded,
    HideWhileConstrained,
    ClearMax,
    Resize(u32, u32),
    Close,
}

struct ConstrainedResizeApp {
    sender: meridian_toolkit::Sender<ConstrainedResizeMsg>,
    min_height: u32,
    max_height: Option<u32>,
    last_state: std::rc::Rc<std::cell::Cell<meridian_toolkit::WindowState>>,
}

impl meridian_toolkit::App for ConstrainedResizeApp {
    type Message = ConstrainedResizeMsg;

    fn update(&mut self, msg: ConstrainedResizeMsg) {
        match msg {
            ConstrainedResizeMsg::Geometry(geometry) => {
                self.last_state.set(geometry.state);
            }
            ConstrainedResizeMsg::ShowExpanded => {
                self.max_height = None;
                self.min_height = 349;
                self.sender.resize(360, 720);
            }
            ConstrainedResizeMsg::HideWhileConstrained => {
                self.max_height = Some(307);
            }
            ConstrainedResizeMsg::ClearMax => {
                self.max_height = None;
            }
            ConstrainedResizeMsg::Resize(w, h) => {
                self.sender.resize(w, h);
            }
            ConstrainedResizeMsg::Close => {
                self.sender.close();
            }
        }
    }

    fn body(&self, _: &Context) -> meridian_toolkit::Body<ConstrainedResizeMsg> {
        let mut body = meridian_toolkit::Body::page(
            meridian_toolkit::Page::new(label("Deck")).title("ResizeContract"),
        )
        .window_min_size(360, self.min_height)
        .on_window_change(ConstrainedResizeMsg::Geometry);
        if let Some(max_h) = self.max_height {
            body = body.window_max_size(0, max_h);
        }
        body
    }
}

#[test]
fn live_programmatic_resize_works_after_compositor_resize_respects_tiled_and_keeps_maximized_bounds()
 {
    let session = Session::start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).expect("session display");
        let last_state = std::rc::Rc::new(std::cell::Cell::new(
            meridian_toolkit::WindowState::default(),
        ));
        let tracked = std::rc::Rc::clone(&last_state);
        let running = meridian_toolkit::Program::new("org.hexmoss.ResizeContract")
            .name("ResizeContract")
            .size(480, 307)
            .show_on(&display, move |sender, _| ConstrainedResizeApp {
                sender,
                min_height: 307,
                max_height: Some(307),
                last_state: tracked,
            });

        run_until("window mapped", || {
            compositor
                .windows()
                .iter()
                .any(|w| w.title == "ResizeContract")
        });
        let win_id = compositor
            .windows()
            .into_iter()
            .find(|w| w.title == "ResizeContract")
            .expect("ResizeContract")
            .id;

        // Compositor resize clamped by max_height=307 must not lock floating programmatic resize.
        compositor.resize_window(win_id, 360, 320);
        run_until("resized to 360x307", || {
            let info = compositor.window(win_id);
            (info.width, info.height) == (360, 307)
        });

        running.sender().send(ConstrainedResizeMsg::ShowExpanded);
        run_until("expanded after compositor resize", || {
            let info = compositor.window(win_id);
            (info.width, info.height) == (360, 720)
        });

        // Setting window_max_size while maximized must not collapse the maximized height.
        compositor.maximize(win_id, true);
        run_until("maximized", || {
            let info = compositor.window(win_id);
            info.maximized && info.width > 600
        });
        let maximized_dims = {
            let info = compositor.window(win_id);
            (info.width, info.height)
        };
        running
            .sender()
            .send(ConstrainedResizeMsg::HideWhileConstrained);
        for _ in 0..5 {
            crate::looping::turn();
            display.roundtrip();
        }
        let still_max = compositor.window(win_id);
        assert!(still_max.maximized);
        assert_eq!(
            (still_max.width, still_max.height),
            maximized_dims,
            "maximized window must not collapse when window_max_size is set"
        );

        // Tiling sets WindowState.tiled and ignores Sender::resize until untiled.
        running.sender().send(ConstrainedResizeMsg::ClearMax);
        compositor.maximize(win_id, false);
        run_until("unmaximized", || !compositor.window(win_id).maximized);
        compositor.focus(win_id);
        compositor.chord(&["Super_L", "Left"]);
        run_until("window reports tiled state and commits tiled size", || {
            last_state.get().tiled && compositor.window(win_id).width < 600
        });
        let tiled_dims = {
            let info = compositor.window(win_id);
            (info.width, info.height)
        };
        running
            .sender()
            .send(ConstrainedResizeMsg::Resize(400, 360));
        for _ in 0..5 {
            crate::looping::turn();
            display.roundtrip();
        }
        let still_tiled = compositor.window(win_id);
        assert_eq!((still_tiled.width, still_tiled.height), tiled_dims);

        compositor.chord(&["Super_L", "Down"]);
        run_until("window clears tiled state", || !last_state.get().tiled);
        running
            .sender()
            .send(ConstrainedResizeMsg::Resize(440, 380));
        run_until("resized after untiling", || {
            let info = compositor.window(win_id);
            (info.width, info.height) == (440, 380)
        });

        running.sender().send(ConstrainedResizeMsg::Close);
        run_until("window closed", || compositor.windows().is_empty());
    })
    .expect("the thread's own loop");
}

#[derive(Clone)]
enum SettleResizeMsg {
    Sized(f32),
    Shown,
    Close,
}

struct SettleResizeComponent {
    sender: meridian_toolkit::Sender<SettleResizeMsg>,
    requested: bool,
    last_height: u32,
    height_on_first_draw: std::rc::Rc<std::cell::Cell<Option<u32>>>,
    closed: bool,
}

impl Component for SettleResizeComponent {
    type Message = SettleResizeMsg;

    fn update(&mut self, msg: SettleResizeMsg) {
        match msg {
            SettleResizeMsg::Sized(height) => {
                self.last_height = height.round() as u32;
                if !self.requested {
                    self.requested = true;
                    self.sender.resize(480, 420);
                }
            }
            SettleResizeMsg::Shown => {
                self.height_on_first_draw.set(Some(self.last_height));
            }
            SettleResizeMsg::Close => self.closed = true,
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<SettleResizeMsg>> {
        use meridian_toolkit::WidgetLayout;

        if self.closed {
            return Vec::new();
        }
        vec![
            window(
                "main",
                WindowOptions::new()
                    .title("SettleResize")
                    .size(480, 300)
                    .min_size(320, 240),
                label("Settle")
                    .expand()
                    .on_sized(|_, height| SettleResizeMsg::Sized(height)),
            )
            .on_shown(SettleResizeMsg::Shown),
        ]
    }
}

#[test]
fn resize_command_from_layout_callback_settles_before_first_draw() {
    let session = Session::start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).expect("session display");
        let first_draw = std::rc::Rc::new(std::cell::Cell::new(None));
        let tracked = std::rc::Rc::clone(&first_draw);
        let running = Running::new(&display, move |sender| SettleResizeComponent {
            sender,
            requested: false,
            last_height: 0,
            height_on_first_draw: tracked,
            closed: false,
        });

        run_until("first draw completed", || first_draw.get().is_some());
        assert_eq!(
            first_draw.get(),
            Some(420),
            "Sender::resize emitted from initial layout callback must settle before frame one commits"
        );

        running.sender().send(SettleResizeMsg::Close);
        run_until("window closed", || compositor.windows().is_empty());
    })
    .expect("the thread's own loop");
}

#[derive(Clone)]
enum UnmaximizeCompactMsg {
    Geometry(meridian_toolkit::WindowGeometry),
    Expand,
    Hide,
    Close,
}

struct UnmaximizeCompactApp {
    sender: meridian_toolkit::Sender<UnmaximizeCompactMsg>,
    compact: bool,
    was_constrained: bool,
    geometries: std::rc::Rc<std::cell::RefCell<Vec<(u32, u32, bool)>>>,
}

impl meridian_toolkit::App for UnmaximizeCompactApp {
    type Message = UnmaximizeCompactMsg;

    fn update(&mut self, msg: Self::Message) {
        match msg {
            UnmaximizeCompactMsg::Geometry(geo) => {
                let width = geo.width.round() as u32;
                let height = geo.height.round() as u32;
                self.geometries
                    .borrow_mut()
                    .push((width, height, geo.state.maximized));
                let constrained = geo.state.maximized || geo.state.fullscreen || geo.state.tiled;
                let was_constrained = std::mem::replace(&mut self.was_constrained, constrained);
                if self.compact && was_constrained && !constrained {
                    self.sender.resize(width, 307);
                }
            }
            UnmaximizeCompactMsg::Expand => {
                self.compact = false;
                self.sender.resize(480, 560);
            }
            UnmaximizeCompactMsg::Hide => self.compact = true,
            UnmaximizeCompactMsg::Close => self.sender.close(),
        }
    }

    fn body(&self, _: &Context) -> meridian_toolkit::Body<Self::Message> {
        let mut body = meridian_toolkit::Body::page(
            meridian_toolkit::Page::new(label("Deck")).title("UnmaximizeCompact"),
        )
        .window_min_size(360, 307)
        .on_window_change(UnmaximizeCompactMsg::Geometry);
        if self.compact {
            body = body.window_max_size(0, 307);
        }
        body
    }
}

#[test]
fn unmaximizing_delivers_atomic_floating_geometry_without_stale_maximized_width() {
    let session = Session::start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).expect("session display");
        let geometries = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let tracked = std::rc::Rc::clone(&geometries);
        let running = meridian_toolkit::Program::new("org.hexmoss.UnmaximizeCompact")
            .name("UnmaximizeCompact")
            .size(480, 307)
            .show_on(&display, move |sender, _| UnmaximizeCompactApp {
                sender,
                compact: true,
                was_constrained: false,
                geometries: tracked,
            });
        run_until("window mapped", || {
            compositor
                .windows()
                .iter()
                .any(|w| w.title == "UnmaximizeCompact")
        });
        let win_id = compositor
            .windows()
            .into_iter()
            .find(|w| w.title == "UnmaximizeCompact")
            .expect("UnmaximizeCompact")
            .id;

        running.sender().send(UnmaximizeCompactMsg::Expand);
        run_until("expanded to 480x560", || {
            let info = compositor.window(win_id);
            (info.width, info.height) == (480, 560)
        });

        geometries.borrow_mut().clear();
        compositor.maximize(win_id, true);
        run_until("maximized", || {
            let info = compositor.window(win_id);
            info.maximized && info.width > 600
        });
        assert!(
            geometries
                .borrow()
                .iter()
                .all(|&(w, _, max)| !max || w > 600),
            "maximize must not emit stale floating width with maximized=true: {:?}",
            geometries.borrow()
        );

        running.sender().send(UnmaximizeCompactMsg::Hide);
        for _ in 0..5 {
            crate::looping::turn();
            display.roundtrip();
        }
        geometries.borrow_mut().clear();
        compositor.maximize(win_id, false);
        run_until("unmaximized to floating", || {
            !compositor.window(win_id).maximized
                && geometries.borrow().iter().any(|&(_, _, max)| !max)
        });
        for _ in 0..5 {
            crate::looping::turn();
            display.roundtrip();
        }
        assert!(
            geometries
                .borrow()
                .iter()
                .all(|&(w, h, max)| !max && w == 480 && h == 307),
            "unmaximize must deliver atomic (480, 307) instead of stale maximized width: {:?}",
            geometries.borrow()
        );
        let restored = compositor.window(win_id);
        assert_eq!((restored.width, restored.height), (480, 307));

        running.sender().send(UnmaximizeCompactMsg::Close);
        run_until("window closed", || compositor.windows().is_empty());
    })
    .expect("the thread's own loop");
}

#[derive(Clone)]
enum FocusAppMsg {
    Escape,
    Close,
}

struct FocusAppComponent {
    escapes: std::rc::Rc<std::cell::Cell<u32>>,
    closed: bool,
}

impl Component for FocusAppComponent {
    type Message = FocusAppMsg;

    fn update(&mut self, msg: Self::Message) {
        match msg {
            FocusAppMsg::Escape => self.escapes.set(self.escapes.get() + 1),
            FocusAppMsg::Close => self.closed = true,
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Self::Message>> {
        use meridian_toolkit::{WidgetInput, WidgetLayout};

        if self.closed {
            return Vec::new();
        }
        vec![window(
            "main",
            WindowOptions::new().title("FocusApp").size(320, 240),
            label("FocusApp")
                .min_size(320.0, 240.0)
                .shortcut("Escape", FocusAppMsg::Escape),
        )]
    }
}

#[derive(Clone)]
enum LayerMenuMsg {
    Open,
    Placed,
    Dismissed,
    Close,
}

struct LayerMenuComponent {
    open: bool,
    closed: bool,
    placed: std::rc::Rc<std::cell::Cell<bool>>,
    dismissed: std::rc::Rc<std::cell::Cell<bool>>,
}

impl Component for LayerMenuComponent {
    type Message = LayerMenuMsg;

    fn update(&mut self, msg: Self::Message) {
        match msg {
            LayerMenuMsg::Open => self.open = true,
            LayerMenuMsg::Placed => self.placed.set(true),
            LayerMenuMsg::Dismissed => {
                self.open = false;
                self.dismissed.set(true);
            }
            LayerMenuMsg::Close => {
                self.open = false;
                self.closed = true;
            }
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Self::Message>> {
        use meridian_toolkit::{Side, WidgetLayout, surface::layer};

        if self.closed {
            return Vec::new();
        }
        let mut trigger = label("Control").min_size(80.0, 32.0);
        if self.open {
            trigger = trigger
                .popover(Side::Bottom, label("Control Center").min_size(140.0, 90.0))
                .on_popover_placed(|_| LayerMenuMsg::Placed)
                .on_popover_dismissed(LayerMenuMsg::Dismissed);
        }
        vec![layer(
            "bar",
            LayerOptions::new()
                .layer(Layer::Top)
                .anchor(Anchor::Top | Anchor::Left | Anchor::Right)
                .size(0, 32)
                .exclusive_zone(32)
                .namespace("test-bar"),
            trigger,
        )]
    }
}

#[test]
fn escape_dismisses_layer_popup_opened_without_prior_input_without_reaching_focused_window() {
    let session = Session::start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let app_display = Display::from_socket(compositor.connect()).expect("app display");
        let shell_display = Display::from_socket(compositor.connect()).expect("shell display");

        let app_escapes = std::rc::Rc::new(std::cell::Cell::new(0));
        let bar_placed = std::rc::Rc::new(std::cell::Cell::new(false));
        let bar_dismissed = std::rc::Rc::new(std::cell::Cell::new(false));

        let app_running = Running::new(&app_display, {
            let escapes = std::rc::Rc::clone(&app_escapes);
            move |_| FocusAppComponent {
                escapes,
                closed: false,
            }
        });
        let shell_running = Running::new(&shell_display, {
            let placed = std::rc::Rc::clone(&bar_placed);
            let dismissed = std::rc::Rc::clone(&bar_dismissed);
            move |_| LayerMenuComponent {
                open: false,
                closed: false,
                placed,
                dismissed,
            }
        });

        run_until("app window focused and bar mapped", || {
            shell_running.wl_surface("bar").is_some()
                && compositor
                    .windows()
                    .iter()
                    .any(|w| w.title == "FocusApp" && w.focused)
        });
        compositor.settle();

        // Open the layer popup programmatically without any pointer, touch, or key input on the bar.
        shell_running.sender().send(LayerMenuMsg::Open);
        run_until("layer popup placed", || bar_placed.get());
        compositor.settle();

        compositor.tap("Escape");
        run_until("escape dismissed popup or reached app", || {
            bar_dismissed.get() || app_escapes.get() > 0
        });
        compositor.settle();
        app_display.roundtrip();
        for _ in 0..5 {
            crate::looping::turn();
        }

        assert!(
            bar_dismissed.get(),
            "Escape must dismiss a layer popup opened without prior input on its surface"
        );
        assert_eq!(
            app_escapes.get(),
            0,
            "Escape must not reach the focused app window while the layer popup is open"
        );

        compositor.tap("Escape");
        run_until("focused app receives Escape after popup closes", || {
            app_escapes.get() == 1
        });

        shell_running.sender().send(LayerMenuMsg::Close);
        app_running.sender().send(FocusAppMsg::Close);
        run_until("app window closed", || compositor.windows().is_empty());
    })
    .expect("the thread's own loop");
}

#[test]
fn shm_slot_v20_uploads_in_place_and_releases_buffer() {
    use std::{
        io::{Seek, SeekFrom, Write},
        os::fd::OwnedFd,
        sync::Arc,
    };

    struct VideoStage {
        sink: meridian_toolkit::FrameSink,
    }

    impl Component for VideoStage {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn view(&self, _: &Context) -> Vec<Surface<()>> {
            vec![window(
                "shm-slot",
                WindowOptions::new().title("ShmSlot").size(120, 120),
                meridian_toolkit::frame_sink(&self.sink),
            )]
        }
    }

    let session = Session::start();
    let compositor = session.compositor();
    crate::looping::on_loop(|| {
        let display = Display::from_socket(compositor.connect()).unwrap();
        let sink = display.frame_sink();
        let pusher = sink.pusher();
        let _app = Running::new(&display, |_| VideoStage { sink: sink.clone() });

        let mut win_id = None;
        run_until("shm slot window mapped", || {
            win_id = compositor
                .windows()
                .into_iter()
                .find(|w| w.title == "ShmSlot")
                .map(|w| w.id);
            win_id.is_some()
        });
        let win_id = win_id.unwrap();
        compositor.move_window(win_id, 100, 100);
        compositor.settle();

        let (width, height) = (64_u32, 64_u32);
        let stride = width * 4;
        let mut backing = tempfile::tempfile().expect("backing shm file");
        let blue_bgrx: Vec<u8> = [0xFF_u8, 0x00, 0x00, 0xFF].repeat((width * height) as usize);
        backing.write_all(&blue_bgrx).expect("write blue");
        let fd = OwnedFd::from(backing.try_clone().expect("clone shm fd"));
        assert!(pusher.register_shm_slot(0, fd, width, height, stride));

        let released_one = Arc::new(AtomicBool::new(false));
        let flag_one = Arc::clone(&released_one);
        assert!(pusher.present_shm_slot(0, move || {
            flag_one.store(true, Ordering::SeqCst);
        }));
        run_until("first v20 shm slot frame painted and released", || {
            released_one.load(Ordering::SeqCst)
                && compositor.screenshot().pixel(160, 160) == [0, 0, 0xFF]
        });

        let green_bgrx: Vec<u8> = [0x00_u8, 0xFF, 0x00, 0xFF].repeat((width * height) as usize);
        backing.seek(SeekFrom::Start(0)).expect("rewind");
        backing.write_all(&green_bgrx).expect("write green");
        let released_two = Arc::new(AtomicBool::new(false));
        let flag_two = Arc::clone(&released_two);
        assert!(pusher.present_shm_slot(0, move || {
            flag_two.store(true, Ordering::SeqCst);
        }));
        run_until(
            "second v20 shm slot frame updated in place and released",
            || {
                released_two.load(Ordering::SeqCst)
                    && compositor.screenshot().pixel(160, 160) == [0, 0xFF, 0]
            },
        );
    })
    .expect("the thread's own loop");
}

#[derive(Clone)]
enum ExportMsg {
    ExportMain,
    OpenAndExportTool,
    ExportMissing,
    CloseAll,
    Got(&'static str, Option<meridian_toolkit::Exported>),
}

struct ExportComp {
    sender: meridian_toolkit::Sender<ExportMsg>,
    show_main: bool,
    show_tool: bool,
    results: Vec<(&'static str, Option<String>)>,
}

impl Component for ExportComp {
    type Message = ExportMsg;

    fn update(&mut self, msg: ExportMsg) {
        match msg {
            ExportMsg::ExportMain => {
                self.sender
                    .export_window(|exported| ExportMsg::Got("main", exported));
            }
            ExportMsg::OpenAndExportTool => {
                self.show_tool = true;
                self.sender
                    .export_window_on("tool", |exported| ExportMsg::Got("tool", exported));
            }
            ExportMsg::ExportMissing => {
                self.sender
                    .export_window_on("absent", |exported| ExportMsg::Got("absent", exported));
            }
            ExportMsg::CloseAll => {
                self.show_main = false;
                self.show_tool = false;
                self.sender
                    .export_window(|exported| ExportMsg::Got("closed", exported));
            }
            ExportMsg::Got(tag, exported) => {
                self.results
                    .push((tag, exported.map(|handle| handle.handle().to_owned())));
            }
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<ExportMsg>> {
        let mut out = Vec::new();
        if self.show_main {
            out.push(window(
                "main",
                WindowOptions::new().title("Main").size(160, 120),
                label("Main"),
            ));
        }
        if self.show_tool {
            out.push(window(
                "tool",
                WindowOptions::new().title("Tool").size(120, 90),
                label("Tool"),
            ));
        }
        out
    }
}

#[test]
fn sender_export_window_exports_live_windows_and_handles_missing() {
    let session = Session::start();
    crate::looping::on_loop(|| {
        let display =
            Display::from_socket(session.compositor().connect()).expect("the session's display");
        let running = Running::new(&display, |sender| ExportComp {
            sender,
            show_main: true,
            show_tool: false,
            results: Vec::new(),
        });
        run_until("main window mapped", || {
            !session.compositor().windows().is_empty()
        });

        running.sender().send(ExportMsg::ExportMain);
        run_until("main window exported", || {
            running.with(|comp| !comp.results.is_empty())
        });

        running.sender().send(ExportMsg::OpenAndExportTool);
        run_until("tool window exported", || {
            running.with(|comp| comp.results.len() >= 2)
        });

        running.sender().send(ExportMsg::ExportMissing);
        run_until("missing export resolved", || {
            running.with(|comp| comp.results.len() >= 3)
        });

        running.sender().send(ExportMsg::CloseAll);
        run_until("closed export resolved", || {
            running.with(|comp| comp.results.len() >= 4)
        });

        let results = running.with(|comp| comp.results.clone());
        assert!(
            results[0].0 == "main"
                && results[0]
                    .1
                    .as_deref()
                    .is_some_and(|handle| !handle.is_empty()),
            "main export should yield a live handle: {:?}",
            results[0]
        );
        assert!(
            results[1].0 == "tool"
                && results[1]
                    .1
                    .as_deref()
                    .is_some_and(|handle| !handle.is_empty()),
            "tool export should yield a live handle: {:?}",
            results[1]
        );
        assert_ne!(results[0].1, results[1].1);
        assert_eq!(results[2], ("absent", None));
        assert_eq!(results[3], ("closed", None));
    })
    .expect("the thread's own loop");
}
