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
