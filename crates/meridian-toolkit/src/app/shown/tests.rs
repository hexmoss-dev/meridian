use std::cell::RefCell;

use meridian_canvas::{Channel, Edit};
use meridian_motion::Spring;
use meridian_style::{Choices, Style};
use meridian_text::Typesetter;
use wayland_client::protocol::wl_surface::WlSurface;

use super::{layer_snaps_on_resize, window_shape_changed};
use crate::{
    Widget, WidgetLayout, WidgetMotion,
    app::{Drawn, On},
    column,
    display::Display,
    empty,
    focus::touch_tests::spawn_loupe_stub_server,
    label,
    surface::{Anchor, LayerOptions, Showing, Told},
    tree::{Node, Place},
    view::{Axis, View, lazy_grid, scroll},
};

struct TestShowing {
    surface: WlSurface,
    edits: RefCell<Vec<Edit>>,
}

impl TestShowing {
    fn new(display: &Display) -> Self {
        let shared = display.shared();
        let surface = shared.globals.compositor.create_surface(
            &shared.handle,
            std::sync::Arc::new(std::sync::Mutex::new(Told::default())),
        );
        Self {
            surface,
            edits: RefCell::new(Vec::new()),
        }
    }
}

impl Showing for TestShowing {
    fn size(&self) -> Option<(u32, u32)> {
        None
    }
    fn closed(&self) -> bool {
        false
    }
    fn pending(&self) -> bool {
        false
    }
    fn take_settled(&self) -> Vec<u32> {
        Vec::new()
    }
    fn take_input(&self) -> Vec<(crate::seat::Input, std::time::Instant)> {
        Vec::new()
    }
    fn put_back(&self, _: Vec<(crate::seat::Input, std::time::Instant)>) {}
    fn edit(&self, edits: &[Edit]) {
        self.edits.borrow_mut().extend_from_slice(edits);
    }
    fn take_frame(&self) -> bool {
        true
    }
    fn await_frame(&self) {}
    fn wl_surface(&self) -> &WlSurface {
        &self.surface
    }
    fn want_cursor(&self, _: Option<crate::view::Cursor>) {}
}

#[test]
fn layer_snaps_on_resize_distinguishes_content_sized_and_stretched_axes() {
    let banners = LayerOptions::new().anchor(Anchor::Top | Anchor::Right);
    assert!(!layer_snaps_on_resize(&banners, None, (408, 165)));
    assert!(!layer_snaps_on_resize(
        &banners,
        Some((408, 165)),
        (408, 292)
    ));

    let dock = LayerOptions::new()
        .anchor(Anchor::Bottom | Anchor::Left | Anchor::Right)
        .size(0, 100);
    assert!(layer_snaps_on_resize(&dock, Some((1280, 100)), (1920, 100)));
    assert!(layer_snaps_on_resize(&dock, Some((1280, 100)), (1280, 120)));
    assert!(!layer_snaps_on_resize(
        &dock,
        Some((1280, 100)),
        (1280, 100)
    ));
}

fn snap_test_view(wide: bool) -> View<()> {
    let grid: View<()> = lazy_grid(2, 8, (140.0, 40.0), |i| {
        empty().min_size(120.0, 32.0).key(i)
    })
    .into();
    let grid = grid.fit_columns(1, 6);
    column![
        ..wide.then(|| label("Sidebar")
            .min_size(120.0, 32.0)
            .fade_transition(Spring::QUICK)
            .key("side")),
        scroll(Axis::Down, grid).expand(),
    ]
    .transition_on_resize(Spring::QUICK, wide)
    .expand()
    .into()
}

fn has_layout_anim(edits: &[Edit]) -> bool {
    edits.iter().any(|edit| {
        matches!(
            edit,
            Edit::Animate(anim)
                if matches!(
                    anim.channel,
                    Channel::Translation | Channel::Bounds | Channel::Opacity
                )
        )
    })
}

fn paint_view(
    drawn: &mut Drawn,
    root: &mut Node<()>,
    gone: &mut Vec<Node<()>>,
    showing: &TestShowing,
    (display, typesetter, style): (&Display, &mut Typesetter, &Style),
    (view, size, snap_layout): (Option<View<()>>, (u32, u32), bool),
) -> Vec<Edit> {
    if let Some(view) = view {
        root.update(view.styled_in(style), gone);
    }
    showing.edits.borrow_mut().clear();
    let on = On {
        surface: showing,
        parent: None,
        size,
        content: Place {
            x: 0.0,
            y: 0.0,
            width: size.0 as f32,
            height: size.1 as f32,
        },
        solid: None,
        shows: true,
        track_arrivals: false,
        snap_layout,
        snap_on_resize: true,
        snap_glass_ink: false,
    };
    let _ = drawn.draw(on, root, gone, None, display, typesetter, style);
    std::mem::take(&mut *showing.edits.borrow_mut())
}

#[test]
fn state_snap_suppresses_resize_and_lazy_grid_transitions_while_drag_resize_keeps_them() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let showing = TestShowing::new(&display);
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();

    let mut root = Node::new(snap_test_view(false).styled_in(&style));
    let mut drawn = Drawn::default();
    let mut gone = Vec::new();
    let _ = paint_view(
        &mut drawn,
        &mut root,
        &mut gone,
        &showing,
        (&display, &mut typesetter, &style),
        (None, (320, 300), false),
    );

    let snapped = paint_view(
        &mut drawn,
        &mut root,
        &mut gone,
        &showing,
        (&display, &mut typesetter, &style),
        (Some(snap_test_view(true)), (960, 300), true),
    );
    assert!(
        !has_layout_anim(&snapped),
        "compositor state snap must suppress resize and LazyGrid transitions: {snapped:?}"
    );

    let settled = paint_view(
        &mut drawn,
        &mut root,
        &mut gone,
        &showing,
        (&display, &mut typesetter, &style),
        (Some(snap_test_view(true)), (960, 300), false),
    );
    assert!(
        !has_layout_anim(&settled),
        "snapped transition keys must stay consumed on the next settled frame: {settled:?}"
    );

    let dragged = paint_view(
        &mut drawn,
        &mut root,
        &mut gone,
        &showing,
        (&display, &mut typesetter, &style),
        (Some(snap_test_view(false)), (320, 300), false),
    );
    assert!(
        dragged.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.channel == Channel::Translation
        )),
        "interactive drag-resize must keep transition_on_resize active: {dragged:?}"
    );

    let toggled = paint_view(
        &mut drawn,
        &mut root,
        &mut gone,
        &showing,
        (&display, &mut typesetter, &style),
        (Some(snap_test_view(true)), (320, 300), false),
    );
    assert!(
        toggled.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.channel == Channel::Translation
        )),
        "user toggle at fixed size must keep transition smooth: {toggled:?}"
    );

    drop(drawn);
    drop(root);
    drop(showing);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn window_shape_changed_detects_maximized_fullscreen_and_tiled_snaps_only() {
    let mut tracked = None;
    // Initial floating draw records baseline without snapping.
    assert!(!window_shape_changed(&mut tracked, (false, false, false)));
    // Interactive drag resize keeps the same shape tuple.
    assert!(!window_shape_changed(&mut tracked, (false, false, false)));
    // Maximize and unmaximize snap.
    assert!(window_shape_changed(&mut tracked, (true, false, false)));
    assert!(!window_shape_changed(&mut tracked, (true, false, false)));
    assert!(window_shape_changed(&mut tracked, (false, false, false)));
    // Fullscreen enter and exit snap.
    assert!(window_shape_changed(&mut tracked, (false, true, false)));
    assert!(window_shape_changed(&mut tracked, (false, false, false)));
    // Tiled enter and exit snap.
    assert!(window_shape_changed(&mut tracked, (false, false, true)));
    assert!(window_shape_changed(&mut tracked, (false, false, false)));
}

#[test]
fn request_window_resize_honors_new_compositor_configure_matching_prior_size() {
    use wayland_protocols::xdg::shell::client::xdg_toplevel;

    use crate::{
        app::{describe::describe, window},
        surface::{
            WindowOptions,
            window_tests::{XdgConfigure, spawn_xdg_stub_server},
        },
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, stub) = spawn_xdg_stub_server(true, 7);
    let display = Display::from_socket(client).expect("display");
    let (asked, _heard) = async_channel::unbounded();
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();
    let mut shown = Vec::new();
    let mut told: Vec<()> = Vec::new();

    stub.configures
        .send(XdgConfigure {
            width: 360,
            height: 720,
            states: vec![
                xdg_toplevel::State::TiledLeft,
                xdg_toplevel::State::TiledRight,
                xdg_toplevel::State::TiledTop,
                xdg_toplevel::State::TiledBottom,
            ],
            serial: 1,
        })
        .expect("initial configure");

    let surface = window(
        "resize-win",
        WindowOptions::new().size(360, 720),
        empty::<()>().min_size(200.0, 200.0),
    );
    assert!(describe(
        &display,
        &asked,
        &mut shown,
        vec![surface],
        &style,
        &mut typesetter,
        &mut told,
    ));
    assert_eq!(shown[0].size(&mut typesetter), Some((360, 720)));

    assert!(shown[0].request_window_resize(360, 500));
    assert_eq!(shown[0].size(&mut typesetter), Some((360, 500)));

    // A newer configure serial explicitly asking for the prior size (360, 720)
    // must clear the programmatic resize request and adopt (360, 720).
    stub.configures
        .send(XdgConfigure {
            width: 360,
            height: 720,
            states: vec![
                xdg_toplevel::State::TiledLeft,
                xdg_toplevel::State::TiledRight,
                xdg_toplevel::State::TiledTop,
                xdg_toplevel::State::TiledBottom,
            ],
            serial: 2,
        })
        .expect("second configure");
    display.roundtrip();

    assert_eq!(
        shown[0].size(&mut typesetter),
        Some((360, 720)),
        "newer compositor configure matching prior size must be honored"
    );

    drop((shown, display));
    stub.join();
}

fn maximized_configure(serial: u32) -> crate::surface::window_tests::XdgConfigure {
    use wayland_protocols::xdg::shell::client::xdg_toplevel::State;

    crate::surface::window_tests::XdgConfigure {
        width: 960,
        height: 640,
        states: vec![
            State::Maximized,
            State::TiledLeft,
            State::TiledRight,
            State::TiledTop,
            State::TiledBottom,
            State::ConstrainedLeft,
            State::ConstrainedRight,
            State::ConstrainedTop,
            State::ConstrainedBottom,
        ],
        serial,
    }
}

fn limit_window(
    title: &str,
    min_size: (u32, u32),
    max_size: (u32, u32),
) -> crate::app::Surface<()> {
    crate::app::window(
        "limit-win",
        crate::surface::WindowOptions::new()
            .title(title)
            .size(480, 307)
            .min_size(min_size.0, min_size.1)
            .max_size(max_size.0, max_size.1),
        empty::<()>().min_size(200.0, 200.0),
    )
}

#[test]
fn window_limit_update_commits_while_waiting_for_frame_callback() {
    use crate::{
        app::describe::describe,
        surface::window_tests::{
            XDG_TOPLEVEL_SET_MAX_SIZE, XDG_TOPLEVEL_SET_MIN_SIZE, spawn_xdg_stub_server,
        },
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, stub) = spawn_xdg_stub_server(true, 7);
    let display = Display::from_socket(client).expect("display");
    let (asked, _heard) = async_channel::unbounded();
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();
    let mut shown = Vec::new();
    let mut told: Vec<()> = Vec::new();
    let apply = |shown: &mut Vec<_>, typesetter: &mut Typesetter, told: &mut Vec<()>, surface| {
        describe(
            &display,
            &asked,
            shown,
            vec![surface],
            &style,
            typesetter,
            told,
        )
    };

    stub.configures
        .send(maximized_configure(1))
        .expect("initial configure");
    assert!(apply(
        &mut shown,
        &mut typesetter,
        &mut told,
        limit_window("Deck", (360, 307), (0, 307))
    ));
    let now = std::time::Instant::now();
    shown[0].draw(&display, &mut typesetter, &style, &style, now);
    shown[0].drawn_once = true;
    display.roundtrip();
    stub.toplevel_opcodes.lock().expect("opcodes").clear();
    assert!(!shown[0].draws_now());

    assert!(!apply(
        &mut shown,
        &mut typesetter,
        &mut told,
        limit_window("Deck 2", (360, 307), (0, 307))
    ));
    assert!(!shown[0].draws_now());

    assert!(!apply(
        &mut shown,
        &mut typesetter,
        &mut told,
        limit_window("Deck 2", (360, 349), (0, 0))
    ));
    assert!(shown[0].draws_now());
    shown[0].draw(&display, &mut typesetter, &style, &style, now);
    display.roundtrip();
    let opcodes = std::mem::take(&mut *stub.toplevel_opcodes.lock().expect("opcodes"));
    assert!(opcodes.contains(&XDG_TOPLEVEL_SET_MIN_SIZE));
    assert!(opcodes.contains(&XDG_TOPLEVEL_SET_MAX_SIZE));
    assert!(!shown[0].surface.showing().pending());

    drop((shown, display));
    stub.join();
}
