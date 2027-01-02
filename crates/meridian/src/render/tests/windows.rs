use std::{
    io::Write,
    os::{fd::AsFd, unix::net::UnixStream},
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_region::WlRegion,
        wl_registry::WlRegistry,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

use super::super::*;
use crate::{
    Config,
    animation::{Kind, Motion, Pose},
    config::{BackendKind, SettingsSource},
    settings::WindowBorder,
    state::State,
    tiling::Tile,
};

struct OpaqueClient {
    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    surface: Option<WlSurface>,
    initial_size: (i32, i32),
    pending_size: (i32, i32),
    buffers: Vec<(tempfile::NamedTempFile, WlShmPool, WlBuffer)>,
}

impl OpaqueClient {
    fn new(size: (i32, i32)) -> Self {
        Self {
            compositor: None,
            shm: None,
            surface: None,
            initial_size: size,
            pending_size: (0, 0),
            buffers: Vec::new(),
        }
    }

    fn commit_opaque(&mut self, conn: &Connection, qh: &QueueHandle<Self>) {
        let (Some(compositor), Some(shm), Some(surface)) =
            (&self.compositor, &self.shm, &self.surface)
        else {
            return;
        };
        let w = if self.pending_size.0 > 0 {
            self.pending_size.0
        } else {
            self.initial_size.0
        };
        let h = if self.pending_size.1 > 0 {
            self.pending_size.1
        } else {
            self.initial_size.1
        };
        let mut file = tempfile::NamedTempFile::new().expect("shm file");
        let len = usize::try_from(w * h * 4).expect("positive bytes");
        file.write_all(&vec![0xff; len]).expect("fill shm");
        let pool = shm.create_pool(file.as_file().as_fd(), w * h * 4, qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, qh, ());
        let region = compositor.create_region(qh, ());
        region.add(0, 0, w, h);
        surface.attach(Some(&buffer), 0, 0);
        surface.set_opaque_region(Some(&region));
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
        region.destroy();
        let _ = conn.flush();
        self.buffers.push((file, pool, buffer));
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for OpaqueClient {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

macro_rules! noop_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for OpaqueClient {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as wayland_client::Proxy>::Event,
                    (): &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }
        )+
    };
}

noop_dispatch!(
    WlCompositor,
    WlSurface,
    WlShm,
    WlShmPool,
    WlBuffer,
    WlRegion
);

impl Dispatch<XdgWmBase, ()> for OpaqueClient {
    fn event(
        _: &mut Self,
        wm: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<XdgToplevel, ()> for OpaqueClient {
    fn event(
        client: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Configure { width, height, .. } = event {
            client.pending_size = (width, height);
        }
    }
}

impl Dispatch<XdgSurface, ()> for OpaqueClient {
    fn event(
        client: &mut Self,
        xdg_surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
            client.commit_opaque(conn, qh);
        }
    }
}

fn headless_state() -> (EventLoop<'static, State>, State, Output) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let mut config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((1280, 800))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    config.desktop.animations.enabled = false;
    config.desktop.look.border = Some(WindowBorder {
        width: 1,
        colors: None,
    });
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    let output = state.shell.outputs[0].clone();
    (event_loop, state, output)
}

fn turn_until(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    mut done: impl FnMut(&State) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(state) {
        assert!(Instant::now() < deadline, "timed out waiting on state");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

fn spawn_window(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    size: (i32, i32),
    title: &str,
) -> (WindowId, thread::JoinHandle<()>) {
    let before = state.shell.windows.len();
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let title = title.to_owned();
    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<OpaqueClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let surface = compositor.create_surface(&qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        toplevel.set_title(title);
        surface.commit();
        let _ = conn.flush();
        let mut data = OpaqueClient::new(size);
        data.compositor = Some(compositor);
        data.shm = Some(shm);
        data.surface = Some(surface);
        while queue.blocking_dispatch(&mut data).is_ok() {}
        drop((toplevel, xdg_surface, wm_base));
    });
    turn_until(state, event_loop, |state| {
        state.shell.windows.len() > before && state.shell.windows[before].mapped
    });
    let id = state.shell.windows[before].id;
    (id, handle)
}

fn has_chrome(elements: &[OutputElement], window: &crate::window::Window) -> bool {
    elements.iter().any(|el| {
        el.id == window.ids.inner_rim
            || el.id == window.ids.outer_rim
            || window.ids.border.contains(&el.id)
            || window.ids.shadow.iter().any(|slice| slice.contains(&el.id))
    })
}

#[test]
fn tiled_window_at_rest_records_cover_and_culls_covered_window_shadow_and_border() {
    let (mut event_loop, mut state, output) = headless_state();
    let (lower_id, lower_client) = spawn_window(&mut state, &mut event_loop, (300, 200), "Lower");
    let (upper_id, upper_client) = spawn_window(&mut state, &mut event_loop, (640, 800), "Upper");

    if let Some(lower) = state.shell.window_mut(lower_id) {
        lower.location = (40, 80).into();
    }
    state.tile(upper_id, &output, Tile::LEFT);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .window(upper_id)
            .is_some_and(|w| w.asked_content().is_some() && w.drawn_as_asked())
    });

    let now = Instant::now();
    let painted = {
        let gpu = state.backend.gpu_mut();
        output_elements(
            &mut gpu.renderer,
            &gpu.assets,
            &output,
            &Target::SDR,
            &mut state.shell,
            now,
            false,
            None,
        )
    };
    let lower = state.shell.window(lower_id).expect("lower");
    let lower_surface_id = crate::scene::surface_id(lower.wl_surface());
    let upper_surface_id =
        crate::scene::surface_id(state.shell.window(upper_id).expect("upper").wl_surface());
    assert!(
        !has_chrome(&painted.elements, lower),
        "floating window covered behind a tiled window at rest must emit zero border or shadow"
    );
    assert!(
        painted.elements.iter().any(|el| el.id == upper_surface_id),
        "covering foreground window must emit its surface"
    );
    assert!(
        !painted.elements.iter().any(|el| el.id == lower_surface_id),
        "completely covered background window must skip surface emission"
    );

    drop((state, event_loop));
    lower_client.join().expect("lower client");
    upper_client.join().expect("upper client");
}

#[test]
fn opaque_kind_resize_and_reshape_windows_cull_covered_window_shadow_and_border() {
    let (mut event_loop, mut state, output) = headless_state();
    let (lower_id, lower_client) = spawn_window(&mut state, &mut event_loop, (260, 180), "Lower");
    let (upper_id, upper_client) = spawn_window(&mut state, &mut event_loop, (560, 440), "Upper");

    if let Some(lower) = state.shell.window_mut(lower_id) {
        lower.location = (80, 100).into();
    }
    if let Some(upper) = state.shell.window_mut(upper_id) {
        upper.location = (20, 40).into();
    }

    let start = Instant::now();
    let mid = start + Duration::from_millis(50);

    // Opaque Kind::Reshape covering lower window must cull lower border/shadow.
    if let Some(upper) = state.shell.window_mut(upper_id) {
        let from = Pose::at(Rectangle::new((10, 30).into(), (600, 480).into()), true);
        upper.motion = Some(Motion::new(Kind::Reshape, from, None, start, 1.0));
    }
    let painted_reshape = {
        let gpu = state.backend.gpu_mut();
        output_elements(
            &mut gpu.renderer,
            &gpu.assets,
            &output,
            &Target::SDR,
            &mut state.shell,
            mid,
            false,
            None,
        )
    };
    let lower = state.shell.window(lower_id).expect("lower");
    assert!(
        !has_chrome(&painted_reshape.elements, lower),
        "window covered behind opaque Kind::Reshape must emit zero border or shadow"
    );

    // Opaque expanding Kind::Resize covering lower window must cull lower border/shadow.
    if let Some(upper) = state.shell.window_mut(upper_id) {
        let from = Pose::at(Rectangle::new((20, 40).into(), (420, 340).into()), true);
        upper.motion = Some(Motion::new(Kind::Resize, from, None, start, 1.0));
    }
    let painted_resize = {
        let gpu = state.backend.gpu_mut();
        output_elements(
            &mut gpu.renderer,
            &gpu.assets,
            &output,
            &Target::SDR,
            &mut state.shell,
            mid,
            false,
            None,
        )
    };
    let lower = state.shell.window(lower_id).expect("lower");
    assert!(
        !has_chrome(&painted_resize.elements, lower),
        "window covered behind opaque Kind::Resize must emit zero border or shadow"
    );

    drop((state, event_loop));
    lower_client.join().expect("lower client");
    upper_client.join().expect("upper client");
}

#[test]
fn ssd_titlebar_horizontal_kind_resize_does_not_retypeset_every_frame() {
    let (mut event_loop, mut state, output) = headless_state();
    let (win_id, client) = spawn_window(
        &mut state,
        &mut event_loop,
        (700, 360),
        "Horizontal Resize Titlebar Cache Test",
    );
    let start = Instant::now();
    let (tb_id, button_ids) = {
        let window = state.shell.window_mut(win_id).expect("window");
        window.location = (40, 40).into();
        window.decorated = true;
        let from = Pose::at(Rectangle::new((40, 40).into(), (360, 400).into()), true);
        window.motion = Some(Motion::new(Kind::Resize, from, None, start, 1.0));
        (window.ids.titlebar, window.ids.buttons)
    };

    let mut first_glyph_ids: Option<Vec<Id>> = None;
    let mut distinct_widths = std::collections::HashSet::new();
    for step in 1..=10 {
        let at = start + Duration::from_millis(step * 12);
        let painted = {
            let gpu = state.backend.gpu_mut();
            output_elements(
                &mut gpu.renderer,
                &gpu.assets,
                &output,
                &Target::SDR,
                &mut state.shell,
                at,
                false,
                None,
            )
        };
        let tb_pos = painted
            .elements
            .iter()
            .position(|el| el.id == tb_id)
            .expect("titlebar element");
        distinct_widths.insert(painted.elements[tb_pos].geometry.size.w);
        let glyph_ids: Vec<Id> = painted.elements[..tb_pos]
            .iter()
            .map(|el| el.id)
            .filter(|id| !button_ids.contains(id))
            .collect();
        assert!(!glyph_ids.is_empty(), "step {step}: expected title glyphs");
        if let Some(expected) = &first_glyph_ids {
            assert_eq!(
                &glyph_ids, expected,
                "step {step}: title text re-typeset during horizontal Kind::Resize"
            );
        } else {
            first_glyph_ids = Some(glyph_ids);
        }
    }
    assert!(
        distinct_widths.len() >= 5,
        "expected animating titlebar width across steps, saw {distinct_widths:?}"
    );

    drop((state, event_loop));
    client.join().expect("client");
}

fn lower_has_chrome(state: &mut State, output: &Output, lower_id: WindowId) -> bool {
    let now = Instant::now();
    let painted = {
        let gpu = state.backend.gpu_mut();
        output_elements(
            &mut gpu.renderer,
            &gpu.assets,
            output,
            &Target::SDR,
            &mut state.shell,
            now,
            false,
            None,
        )
    };
    has_chrome(
        &painted.elements,
        state.shell.window(lower_id).expect("lower"),
    )
}

#[test]
fn live_tiled_seam_drag_culls_occluded_window_within_drawn_intersection_without_overestimating() {
    use crate::{grabs::Edges, settings::TileGaps};

    let (mut event_loop, mut state, output) = headless_state();
    state.shell.desktop.behaviour.tile_gaps = TileGaps { inner: 0, outer: 0 };
    let (lower_id, lower_client) = spawn_window(&mut state, &mut event_loop, (240, 180), "Lower");
    let (upper_id, upper_client) = spawn_window(&mut state, &mut event_loop, (640, 800), "Upper");

    state.tile(upper_id, &output, Tile::LEFT);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .window(upper_id)
            .is_some_and(|w| w.asked_content().is_some() && w.drawn_as_asked())
    });

    // Active shrinking seam drag (!drawn_as_asked): drawn width 640, asked 420.
    state.shell.window_mut(lower_id).expect("lower").location = (40, 80).into();
    state
        .shell
        .window_mut(upper_id)
        .expect("upper")
        .ask_size(Some((420, 800).into()));
    let upper = state.shell.window(upper_id).expect("upper");
    assert!(upper.asked_content().is_some() && !upper.drawn_as_asked());
    assert!(
        !lower_has_chrome(&mut state, &output, lower_id),
        "window strictly inside clipped drawn intersection during shrinking seam drag must be culled"
    );

    // Lower extending past clipped asked width 420 must not be culled.
    state.shell.window_mut(lower_id).expect("lower").location = (300, 80).into();
    assert!(
        lower_has_chrome(&mut state, &output, lower_id),
        "window extending past clipped asked edge must not be culled during shrinking seam drag"
    );

    // Active growing seam drag (!drawn_as_asked): drawn width 640, asked 900.
    state
        .shell
        .window_mut(upper_id)
        .expect("upper")
        .ask_size(Some((900, 800).into()));
    state.shell.window_mut(lower_id).expect("lower").location = (500, 80).into();
    assert!(
        lower_has_chrome(&mut state, &output, lower_id),
        "window extending past actual drawn width must not be culled during growing seam drag"
    );
    state.shell.window_mut(lower_id).expect("lower").location = (40, 80).into();
    assert!(
        !lower_has_chrome(&mut state, &output, lower_id),
        "window strictly inside actual drawn width during growing seam drag must be culled"
    );

    // Top-edge shrink with SSD titlebar clips a gap below the old titlebar position.
    let upper_frame = state.shell.window(upper_id).expect("upper").frame();
    {
        let upper = state.shell.window_mut(upper_id).expect("upper");
        upper.decorated = true;
        let titlebar = upper.titlebar_height();
        upper.resize_anchor = Some((
            Edges {
                top: true,
                ..Edges::default()
            },
            upper_frame,
        ));
        upper.ask_size(Some(
            (640, (upper_frame.size.h - titlebar - 160).max(1)).into(),
        ));
    }
    state.shell.window_mut(lower_id).expect("lower").location = (40, 140).into();
    assert!(
        lower_has_chrome(&mut state, &output, lower_id),
        "window exposed in clipped top-edge shrink band below SSD titlebar must not be culled"
    );

    drop((state, event_loop));
    lower_client.join().expect("lower client");
    upper_client.join().expect("upper client");
}

#[test]
fn adjacent_zero_gap_tiles_jointly_cull_straddling_lower_window() {
    use crate::settings::TileGaps;

    let (mut event_loop, mut state, output) = headless_state();
    state.shell.desktop.behaviour.tile_gaps = TileGaps { inner: 0, outer: 0 };
    let (lower_id, lower_client) = spawn_window(&mut state, &mut event_loop, (300, 200), "Lower");
    let (left_id, left_client) = spawn_window(&mut state, &mut event_loop, (640, 800), "Left");
    let (right_id, right_client) = spawn_window(&mut state, &mut event_loop, (640, 800), "Right");

    // Straddles the x=640 seam between Left (0..640) and Right (640..1280).
    state.shell.window_mut(lower_id).expect("lower").location = (490, 100).into();
    state.tile(left_id, &output, Tile::LEFT);
    state.tile(right_id, &output, Tile::RIGHT);
    turn_until(&mut state, &mut event_loop, |state| {
        [left_id, right_id].into_iter().all(|id| {
            state
                .shell
                .window(id)
                .is_some_and(|w| w.asked_content().is_some() && w.drawn_as_asked())
        })
    });

    assert!(
        !lower_has_chrome(&mut state, &output, lower_id),
        "window straddling two flush zero-gap opaque tiles must emit zero border or shadow"
    );

    // Shrinking Left to 600 exposes x=600..640 over Lower -> must not cull across the gap.
    state
        .shell
        .window_mut(left_id)
        .expect("left")
        .ask_size(Some((600, 800).into()));
    assert!(
        lower_has_chrome(&mut state, &output, lower_id),
        "window visible through exposed seam gap between tiles must not be culled"
    );

    drop((state, event_loop));
    lower_client.join().expect("lower client");
    left_client.join().expect("left client");
    right_client.join().expect("right client");
}

fn rounded_rect_top_bottom_alpha(draw: &Draw<Texture>) -> Option<(f32, f32)> {
    let Draw::Effect { params, .. } = draw else {
        return None;
    };
    let f32_at = |offset: usize| {
        f32::from_ne_bytes([
            params[offset],
            params[offset + 1],
            params[offset + 2],
            params[offset + 3],
        ])
    };
    (params.len() >= 32).then(|| (f32_at(12), f32_at(28)))
}

fn paint_elements(state: &mut State, output: &Output, now: Instant) -> Vec<OutputElement> {
    let gpu = state.backend.gpu_mut();
    output_elements(
        &mut gpu.renderer,
        &gpu.assets,
        output,
        &Target::SDR,
        &mut state.shell,
        now,
        false,
        None,
    )
    .elements
}

#[test]
fn inner_and_outer_rim_order_tokens_and_monotonic_focus_lerp() {
    let (mut event_loop, mut state, output) = headless_state();
    let (win_id, client) = spawn_window(&mut state, &mut event_loop, (320, 220), "Rim");
    let now = Instant::now();

    state.shell.window_mut(win_id).expect("window").in_use = crate::animation::Animated::at(1.0);
    let focused = paint_elements(&mut state, &output, now);
    let window = state.shell.window(win_id).expect("window");
    let (rim_id, outer_id, surface_id) = (
        window.ids.inner_rim,
        window.ids.outer_rim,
        scene::surface_id(window.wl_surface()),
    );
    let shadow_ids = window.ids.shadow;
    let rim_pos = focused.iter().position(|el| el.id == rim_id).expect("rim");
    let surface_pos = focused
        .iter()
        .position(|el| el.id == surface_id)
        .expect("surface");
    let outer_pos = focused
        .iter()
        .position(|el| el.id == outer_id)
        .expect("outer_rim");
    let shadow_pos = focused
        .iter()
        .position(|el| shadow_ids.iter().any(|slices| slices.contains(&el.id)))
        .expect("shadow");
    assert!(
        rim_pos < surface_pos && surface_pos < outer_pos && outer_pos < shadow_pos,
        "order must be inner_rim ({rim_pos}) < surface ({surface_pos}) < outer_rim ({outer_pos}) < shadow ({shadow_pos})"
    );
    assert!(focused[rim_pos].hole.is_some() && focused[rim_pos].opaque.is_empty());
    assert!(focused[outer_pos].hole.is_some() && focused[outer_pos].opaque.is_empty());
    let (active_top, active_bottom) =
        rounded_rect_top_bottom_alpha(&focused[rim_pos].draw).expect("rounded_rect");
    let light_active = meridian_style::WindowRim::ACTIVE;
    assert!((active_top - light_active.top).abs() < 1e-4);
    assert!((active_bottom - light_active.bottom).abs() < 1e-4);
    let (light_outer, _) =
        rounded_rect_top_bottom_alpha(&focused[outer_pos].draw).expect("outer_rim");
    assert!((light_outer - meridian_style::WindowShadow::ACTIVE.outline).abs() < 1e-4);

    // Dark scheme lifts outer hairline strength and lerps monotonically across focus.
    state.shell.desktop.look.dark = true;
    let dark_focused = paint_elements(&mut state, &output, now);
    let dark_rim = dark_focused.iter().find(|el| el.id == rim_id).expect("rim");
    let (dark_top, dark_bottom) =
        rounded_rect_top_bottom_alpha(&dark_rim.draw).expect("rounded_rect");
    let dark_active = meridian_style::WindowRim::ACTIVE_DARK;
    assert!((dark_top - dark_active.top).abs() < 1e-4);
    assert!((dark_bottom - dark_active.bottom).abs() < 1e-4);
    let dark_outer_active = rounded_rect_top_bottom_alpha(
        &dark_focused
            .iter()
            .find(|el| el.id == outer_id)
            .expect("dark outer_rim")
            .draw,
    )
    .expect("outer_rim")
    .0;
    assert!((dark_outer_active - meridian_style::WindowShadow::ACTIVE_DARK.outline).abs() < 1e-4);

    state.shell.window_mut(win_id).expect("window").in_use = crate::animation::Animated::at(0.5);
    let dark_mid = paint_elements(&mut state, &output, now);
    let dark_outer_mid = rounded_rect_top_bottom_alpha(
        &dark_mid
            .iter()
            .find(|el| el.id == outer_id)
            .expect("mid outer_rim")
            .draw,
    )
    .expect("outer_rim")
    .0;
    let dark_inactive_token = meridian_style::WindowShadow::INACTIVE_DARK.outline;
    let expected_mid = f32::midpoint(
        meridian_style::WindowShadow::ACTIVE_DARK.outline,
        dark_inactive_token,
    );
    assert!(
        (dark_outer_mid - expected_mid).abs() < 1e-4 && dark_outer_mid > dark_inactive_token,
        "focus lerp must stay monotonic without dipping below inactive: {dark_outer_mid}"
    );
    state.shell.desktop.look.dark = false;

    state.shell.window_mut(win_id).expect("window").in_use = crate::animation::Animated::at(0.0);
    let unfocused = paint_elements(&mut state, &output, now);
    let unfocused_rim = unfocused.iter().find(|el| el.id == rim_id).expect("rim");
    let (inactive_top, inactive_bottom) =
        rounded_rect_top_bottom_alpha(&unfocused_rim.draw).expect("rounded_rect");
    assert!(active_top > inactive_top && inactive_top > 0.0);
    assert!(active_bottom > inactive_bottom && inactive_bottom > 0.0);

    drop((state, event_loop));
    client.join().expect("client");
}

#[test]
fn default_rims_hide_in_fullscreen_disabled_and_custom_border() {
    let (mut event_loop, mut state, output) = headless_state();
    let (win_id, client) = spawn_window(&mut state, &mut event_loop, (320, 220), "RimGates");
    let now = Instant::now();
    let (rim_id, outer_id, border_ids) = {
        let window = state.shell.window(win_id).expect("window");
        (
            window.ids.inner_rim,
            window.ids.outer_rim,
            window.ids.border,
        )
    };

    state
        .shell
        .window_mut(win_id)
        .expect("window")
        .fullscreen_on = Some(output.clone());
    let full = paint_elements(&mut state, &output, now);
    assert!(full.iter().all(|el| el.id != rim_id && el.id != outer_id));

    state
        .shell
        .window_mut(win_id)
        .expect("window")
        .fullscreen_on = None;
    state.shell.desktop.look.border = None;
    let disabled = paint_elements(&mut state, &output, now);
    assert!(
        disabled
            .iter()
            .all(|el| el.id != rim_id && el.id != outer_id)
    );

    state.shell.desktop.look.border = Some(WindowBorder {
        width: 1,
        colors: None,
    });
    let default_border = paint_elements(&mut state, &output, now);
    assert!(default_border.iter().any(|el| el.id == rim_id));
    assert!(default_border.iter().any(|el| el.id == outer_id));
    assert!(default_border.iter().all(|el| !border_ids.contains(&el.id)));

    state.shell.desktop.look.border = Some(WindowBorder {
        width: 2,
        colors: None,
    });
    let wide_border = paint_elements(&mut state, &output, now);
    assert!(
        wide_border
            .iter()
            .all(|el| el.id != rim_id && el.id != outer_id)
    );
    assert!(wide_border.iter().any(|el| border_ids.contains(&el.id)));

    let green = crate::settings::BorderGradient {
        start: [0.0, 1.0, 0.0, 1.0],
        end: [0.0, 1.0, 0.0, 1.0],
        angle: 0.0,
    };
    state.shell.desktop.look.border = Some(WindowBorder {
        width: 1,
        colors: Some([green, green]),
    });
    let colored_border = paint_elements(&mut state, &output, now);
    assert!(
        colored_border
            .iter()
            .all(|el| el.id != rim_id && el.id != outer_id)
    );
    assert!(colored_border.iter().any(|el| border_ids.contains(&el.id)));

    drop((state, event_loop));
    client.join().expect("client");
}

#[test]
fn window_chrome_edges_match_snapped_frame_at_fractional_scale() {
    let (mut event_loop, mut state, output) = headless_state();
    output.change_current_state(None, None, Some(1.5), None);
    let (win_id, client) = spawn_window(&mut state, &mut event_loop, (801, 465), "Frac");
    {
        let window = state.shell.window_mut(win_id).expect("window");
        window.decorated = true;
        window.location = (101, 101).into();
        window.in_use = crate::animation::Animated::at(1.0);
    }
    let now = Instant::now();
    let elements = paint_elements(&mut state, &output, now);
    let window = state.shell.window(win_id).expect("window");
    let frame = window.frame().to_f64();
    let expected = edges(Place::of(&output).physical_rect(frame));

    let inner = elements
        .iter()
        .find(|el| el.id == window.ids.inner_rim)
        .expect("inner_rim");
    assert_eq!(
        inner.geometry, expected,
        "inner_rim must snap edges identically to window content at 1.5x"
    );

    let titlebar = elements
        .iter()
        .find(|el| el.id == window.ids.titlebar)
        .expect("titlebar");
    assert_eq!(titlebar.geometry.loc.x, expected.loc.x);
    assert_eq!(titlebar.geometry.size.w, expected.size.w);
    assert_eq!(titlebar.geometry.loc.y, expected.loc.y);

    // outer_rim pads `expected` symmetrically by `pad = 2` at 1.5x hairline.
    let outer = elements
        .iter()
        .find(|el| el.id == window.ids.outer_rim)
        .expect("outer_rim");
    let pad = expected.loc.x - outer.geometry.loc.x;
    assert_eq!(pad, 2);
    assert_eq!(outer.geometry.loc.y, expected.loc.y - pad);
    assert_eq!(outer.geometry.size.w, expected.size.w + 2 * pad);
    assert_eq!(outer.geometry.size.h, expected.size.h + 2 * pad);

    drop((state, event_loop));
    client.join().expect("client");
}

#[test]
fn gapped_tiled_window_clips_chrome_to_asked_content_before_commit() {
    let (mut event_loop, mut state, output) = headless_state();
    let (win_id, client) = spawn_window(&mut state, &mut event_loop, (600, 500), "Gapped");
    state.tile(win_id, &output, Tile::LEFT);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .window(win_id)
            .is_some_and(|w| w.frame().size.w > 0 && w.motion.is_none())
    });
    let committed_w = state.shell.window(win_id).expect("window").frame().size.w;
    let shrunk_w = committed_w - 120;
    {
        let window = state.shell.window_mut(win_id).expect("window");
        window.gapped = true;
        let content_h = window.geometry().size.h;
        window.ask_size(Some((shrunk_w, content_h).into()));
    }
    let now = Instant::now();
    let elements = paint_elements(&mut state, &output, now);
    let window = state.shell.window(win_id).expect("window");
    let frame_x = window.frame().loc.x;

    let inner = elements
        .iter()
        .find(|el| el.id == window.ids.inner_rim)
        .expect("inner_rim");
    assert_eq!(inner.geometry.loc.x, frame_x);
    assert_eq!(
        inner.geometry.size.w, shrunk_w,
        "inner_rim must shrink to asked_content width before client commits"
    );

    let outer = elements
        .iter()
        .find(|el| el.id == window.ids.outer_rim)
        .expect("outer_rim");
    assert_eq!(
        outer.geometry.loc.x + outer.geometry.size.w,
        frame_x + shrunk_w + 2
    );

    let right_shadow = elements
        .iter()
        .find(|el| window.ids.shadow.iter().any(|s| s[7] == el.id))
        .expect("right shadow slice");
    assert_eq!(
        right_shadow.geometry.loc.x,
        frame_x + shrunk_w,
        "right shadow edge must align with shrunk tile edge"
    );

    drop((state, event_loop));
    client.join().expect("client");
}

fn spawn_background_layer_client(client_end: UnixStream) -> thread::JoinHandle<()> {
    use wayland_client::delegate_noop;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::{Layer as ClientLayer, ZwlrLayerShellV1},
        zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
    };

    #[derive(Default)]
    struct BgClient {
        configured: bool,
    }
    impl Dispatch<WlRegistry, GlobalListContents> for BgClient {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wayland_client::protocol::wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    delegate_noop!(BgClient: ignore WlCompositor);
    delegate_noop!(BgClient: ignore WlSurface);
    delegate_noop!(BgClient: ignore WlShm);
    delegate_noop!(BgClient: ignore WlShmPool);
    delegate_noop!(BgClient: ignore WlBuffer);
    delegate_noop!(BgClient: ignore ZwlrLayerShellV1);
    impl Dispatch<ZwlrLayerSurfaceV1, ()> for BgClient {
        fn event(
            client: &mut Self,
            layer: &ZwlrLayerSurfaceV1,
            event: zwlr_layer_surface_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
                layer.ack_configure(serial);
                client.configured = true;
            }
        }
    }

    thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<BgClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("compositor");
        let shm: WlShm = globals.bind(&qh, 1..=2, ()).expect("shm");
        let shell: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");

        let surface = compositor.create_surface(&qh, ());
        let ls = shell.get_layer_surface(
            &surface,
            None,
            ClientLayer::Background,
            "wallpaper-client".to_owned(),
            &qh,
            (),
        );
        ls.set_size(200, 200);
        surface.commit();
        conn.flush().expect("flush init");

        let mut data = BgClient::default();
        while !data.configured {
            queue.blocking_dispatch(&mut data).expect("configure");
        }
        let mut file = tempfile::NamedTempFile::new().expect("shm file");
        file.write_all(&vec![0x88; 200 * 200 * 4])
            .expect("fill shm");
        let pool = shm.create_pool(file.as_file().as_fd(), 200 * 200 * 4, &qh, ());
        let buffer = pool.create_buffer(0, 200, 200, 200 * 4, wl_shm::Format::Xrgb8888, &qh, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, 200, 200);
        surface.commit();
        conn.flush().expect("flush buffer");
        while queue.blocking_dispatch(&mut data).is_ok() {}
    })
}

#[test]
fn background_layer_renders_behind_overview_backdrop() {
    let (mut event_loop, mut state, output) = headless_state();
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let bg_client = spawn_background_layer_client(client_end);

    turn_until(&mut state, &mut event_loop, |_state| {
        let map = crate::layers::map_of(&output);
        crate::layers::stacked(&map, crate::layers::Layer::Background)
            .iter()
            .any(|s| scene::is_mapped(s.wl_surface()))
    });
    let bg_id = {
        let map = crate::layers::map_of(&output);
        let bg = crate::layers::stacked(&map, crate::layers::Layer::Background)
            .first()
            .expect("background layer surface");
        scene::surface_id(bg.wl_surface())
    };

    state.open_overview();
    let dim_id = state.shell.overview.as_ref().expect("overview").dim;
    let elements = paint_elements(&mut state, &output, Instant::now() + Duration::from_secs(2));
    let dim_pos = elements
        .iter()
        .position(|el| el.id == dim_id)
        .expect("overview backdrop dim");
    let bg_pos = elements
        .iter()
        .position(|el| el.id == bg_id)
        .expect("background layer element");
    assert!(
        dim_pos < bg_pos,
        "overview backdrop dim ({dim_pos}) must paint in front of Layer::Background ({bg_pos})"
    );

    drop((state, event_loop));
    bg_client.join().expect("bg client");
}

fn surface_paint_pos(elements: &[OutputElement], window: &crate::window::Window) -> Option<usize> {
    let surface_id = scene::surface_id(window.wl_surface());
    elements.iter().position(|el| el.id == surface_id)
}

fn move_overview_focus_ring_to(state: &mut State, target: WindowId) {
    for key in [
        crate::seat::keyboard::Keysym::Left,
        crate::seat::keyboard::Keysym::Right,
    ] {
        for _ in 0..4 {
            if state
                .shell
                .overview
                .as_ref()
                .and_then(crate::overview::Overview::selected)
                == Some(target)
            {
                return;
            }
            state.overview_key(key, None);
        }
    }
}

fn assert_painted_in_front(
    state: &mut State,
    output: &Output,
    now: Instant,
    front: WindowId,
    behind: &[WindowId],
    label: &str,
) {
    let elements = paint_elements(state, output, now);
    let front_pos = surface_paint_pos(&elements, state.shell.window(front).expect("front"))
        .expect("front painted");
    for &other in behind {
        let other_pos = surface_paint_pos(&elements, state.shell.window(other).expect("other"))
            .expect("other painted");
        assert!(
            front_pos < other_pos,
            "{label}: {front:?} ({front_pos}) must paint in front of {other:?} ({other_pos})"
        );
    }
}

#[test]
fn overview_exit_keeps_destination_active_window_in_front_of_focus_ring_window_across_presets() {
    use crate::animation::MotionStyle;

    for style in MotionStyle::ALL {
        let (mut event_loop, mut state, output) = headless_state();
        state.shell.desktop.animations.enabled = true;
        state.shell.desktop.animations.speed = 1.0;
        state.shell.desktop.animations.style = style;

        let (a_id, a_client) = spawn_window(&mut state, &mut event_loop, (480, 340), "Window A");
        let (b_id, b_client) = spawn_window(&mut state, &mut event_loop, (480, 340), "Window B");
        let (c_id, c_client) = spawn_window(&mut state, &mut event_loop, (480, 340), "Window C");
        for (id, x, y) in [(a_id, 120, 120), (b_id, 200, 160), (c_id, 280, 200)] {
            if let Some(window) = state.shell.window_mut(id) {
                window.location = (x, y).into();
                window.motion = None;
            }
        }
        state.focus(Some(c_id));

        // 1) Cancel and scrub exit while Window A holds the focus ring: active C stays in front.
        state.open_overview();
        move_overview_focus_ring_to(&mut state, a_id);
        assert_eq!(
            state
                .shell
                .overview
                .as_ref()
                .and_then(crate::overview::Overview::selected),
            Some(a_id)
        );
        assert_eq!(state.focused(), Some(c_id));

        if let Some(overview) = state.shell.overview.as_mut() {
            overview.shown = crate::animation::Animated::at(1.0);
        }
        state.overview_hold(0.5);
        assert_painted_in_front(
            &mut state,
            &output,
            Instant::now(),
            c_id,
            &[a_id],
            &format!("{style:?} scrub exit"),
        );

        state.close_overview(None);
        let exit_start = Instant::now();
        for ms in [0, 40, 120, 260] {
            assert_painted_in_front(
                &mut state,
                &output,
                exit_start + Duration::from_millis(ms),
                c_id,
                &[a_id],
                &format!("{style:?} cancel exit +{ms}ms"),
            );
        }
        let settled = exit_start + Duration::from_secs(3);
        state.shell.finish_animations(settled);
        assert!(state.shell.overview.is_none());
        assert_painted_in_front(
            &mut state,
            &output,
            settled,
            c_id,
            &[a_id],
            &format!("{style:?} post-exit"),
        );

        // 2) Choosing Window B keeps destination B strictly in front of A and C.
        state.open_overview();
        move_overview_focus_ring_to(&mut state, a_id);
        state.close_overview(Some(b_id));
        let choose_start = Instant::now();
        for ms in [0, 40, 120, 260] {
            assert_painted_in_front(
                &mut state,
                &output,
                choose_start + Duration::from_millis(ms),
                b_id,
                &[a_id, c_id],
                &format!("{style:?} choose B +{ms}ms"),
            );
        }

        // 3) Always-on-top window stays strictly in front during enter and exit.
        state
            .shell
            .finish_animations(choose_start + Duration::from_secs(3));
        if let Some(window) = state.shell.window_mut(c_id) {
            window.above = true;
        }
        state.focus(Some(a_id));
        state.open_overview();
        state.close_overview(Some(b_id));
        assert_painted_in_front(
            &mut state,
            &output,
            Instant::now() + Duration::from_millis(60),
            c_id,
            &[b_id],
            &format!("{style:?} always-on-top"),
        );

        drop((state, event_loop));
        a_client.join().expect("a client");
        b_client.join().expect("b client");
        c_client.join().expect("c client");
    }
}

#[test]
fn switcher_reuses_single_card_shadow_texture_and_background_minimize_stays_behind_focused() {
    use crate::{animation::MotionStyle, settings::Modifiers};

    let (mut event_loop, mut state, output) = headless_state();
    state.shell.desktop.animations.enabled = true;
    state.shell.desktop.animations.speed = 1.0;
    state.shell.desktop.animations.style = MotionStyle::StackLift;

    let (bg_id, bg_client) = spawn_window(&mut state, &mut event_loop, (480, 340), "Background");
    let (fg_id, fg_client) = spawn_window(&mut state, &mut event_loop, (480, 340), "Foreground");
    for (id, x, y) in [(bg_id, 120, 120), (fg_id, 180, 160)] {
        if let Some(window) = state.shell.window_mut(id) {
            window.location = (x, y).into();
            window.motion = None;
        }
    }
    state.focus(Some(fg_id));

    // 1) Switcher opening and closing across fractional scales must reuse one
    // cached GPU shadow texture (resting PANEL_RADIUS) with zero re-bakes.
    state.switch_windows(
        false,
        false,
        Modifiers {
            alt: true,
            ..Modifiers::default()
        },
    );
    let opened = Instant::now();
    let shadow_id = state.shell.switcher.as_ref().expect("switcher").card.shadow[0];
    let first_els = paint_elements(&mut state, &output, opened + Duration::from_millis(145));
    let first_tex = first_els
        .iter()
        .find(|el| el.id == shadow_id)
        .and_then(|el| match &el.draw {
            Draw::Texture(sampled) => Some(sampled.image.clone()),
            _ => None,
        })
        .expect("switcher card shadow emitted");

    for ms in [175, 220, 300, 600] {
        let els = paint_elements(&mut state, &output, opened + Duration::from_millis(ms));
        let tex = els
            .iter()
            .find(|el| el.id == shadow_id)
            .and_then(|el| match &el.draw {
                Draw::Texture(sampled) => Some(&sampled.image),
                _ => None,
            })
            .expect("switcher card shadow emitted");
        assert!(
            tex.same(&first_tex),
            "switcher shadow re-baked a different texture at +{ms}ms"
        );
    }
    state.close_switcher(false);

    // 2) Minimizing a background window must keep it behind the foreground
    // window on frame 1 (never popping in front of the focused window).
    state.set_minimized(bg_id, true);
    let bg_min_els = paint_elements(
        &mut state,
        &output,
        Instant::now() + Duration::from_millis(20),
    );
    let bg_pos = surface_paint_pos(&bg_min_els, state.shell.window(bg_id).expect("bg"))
        .expect("bg painted while minimizing");
    let fg_pos =
        surface_paint_pos(&bg_min_els, state.shell.window(fg_id).expect("fg")).expect("fg painted");
    assert!(
        fg_pos < bg_pos,
        "minimizing background window ({bg_pos}) popped in front of focused window ({fg_pos})"
    );

    drop((state, event_loop));
    bg_client.join().expect("bg client");
    fg_client.join().expect("fg client");
}

#[test]
fn depth_peel_workspace_switch_recedes_outgoing_behind_incoming() {
    use crate::animation::MotionStyle;

    let (mut event_loop, mut state, output) = headless_state();
    state.shell.desktop.animations.enabled = true;
    state.shell.desktop.animations.speed = 1.0;
    state.shell.desktop.animations.style = MotionStyle::DepthPeel;

    let (w1, c1) = spawn_window(&mut state, &mut event_loop, (480, 340), "WS1");
    state.shell.workspaces.grow_to(&output.name(), 2);
    state.switch_workspace(1);
    let (w2, c2) = spawn_window(&mut state, &mut event_loop, (480, 340), "WS2");
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));
    state.switch_workspace(0);
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));

    state.switch_workspace(1);
    let mid = Instant::now() + Duration::from_millis(80);
    let els = paint_elements(&mut state, &output, mid);
    let pos_w1 = surface_paint_pos(&els, state.shell.window(w1).expect("w1")).expect("w1");
    let pos_w2 = surface_paint_pos(&els, state.shell.window(w2).expect("w2")).expect("w2");
    assert!(
        pos_w2 < pos_w1,
        "DepthPeel incoming WS1 ({pos_w2}) must paint in front of receding outgoing WS0 ({pos_w1})"
    );
    let w1_el = &els[pos_w1];
    let w2_el = &els[pos_w2];
    assert!(
        w1_el.rotation.is_none() && w2_el.rotation.is_none(),
        "DepthPeel must not rotate windows"
    );
    assert!(
        (w1_el.alpha - 1.0).abs() < 1e-4 && (w2_el.alpha - 1.0).abs() < 1e-4,
        "DepthPeel outgoing ({}) and incoming ({}) must both stay opaque",
        w1_el.alpha,
        w2_el.alpha
    );
    assert!(
        w1_el.geometry.size.w < w2_el.geometry.size.w,
        "DepthPeel outgoing ({:?}) must scale down behind incoming ({:?})",
        w1_el.geometry.size,
        w2_el.geometry.size
    );

    drop((state, event_loop));
    c1.join().expect("c1");
    c2.join().expect("c2");
}

#[test]
fn depth_peel_workspace_switch_keeps_outgoing_opaque_occludes_stack_and_clips_without_popout() {
    use crate::animation::MotionStyle;

    let (mut event_loop, mut state, output) = headless_state();
    state.shell.desktop.animations.enabled = true;
    state.shell.desktop.animations.speed = 1.0;
    state.shell.desktop.animations.style = MotionStyle::DepthPeel;

    let (back, back_client) = spawn_window(&mut state, &mut event_loop, (600, 420), "WS0-BG");
    let (front, front_client) = spawn_window(&mut state, &mut event_loop, (800, 560), "WS0-FG");
    for (id, x, y) in [(back, 260, 140), (front, 200, 100)] {
        if let Some(window) = state.shell.window_mut(id) {
            window.location = (x, y).into();
            window.motion = None;
        }
    }
    state.focus(Some(front));
    state.shell.workspaces.grow_to(&output.name(), 2);
    state.switch_workspace(1);
    let (w2, c2) = spawn_window(&mut state, &mut event_loop, (480, 340), "WS1");
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));
    state.switch_workspace(0);
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));

    // Mid-switch: outgoing front window stays 100% opaque and occludes the
    // stacked background window behind it on the same workspace.
    state.switch_workspace(1);
    let mid = Instant::now() + Duration::from_millis(80);
    let els = paint_elements(&mut state, &output, mid);
    let front_pos =
        surface_paint_pos(&els, state.shell.window(front).expect("front")).expect("front");
    let w2_pos = surface_paint_pos(&els, state.shell.window(w2).expect("w2")).expect("w2");
    assert!(
        w2_pos < front_pos,
        "incoming WS1 must paint in front of WS0"
    );
    assert!(
        (els[front_pos].alpha - 1.0).abs() < 1e-4,
        "DepthPeel outgoing window must stay opaque (alpha=1.0), got {}",
        els[front_pos].alpha
    );
    assert!(
        surface_paint_pos(&els, state.shell.window(back).expect("back")).is_none(),
        "occluded background window on outgoing DepthPeel workspace must not bleed through"
    );

    // Near end of switch (`apart = -0.99` while WS0 is outgoing): even a full-width
    // outgoing window must clip cleanly to the incoming workspace edge (~1% of output
    // width onscreen), preventing abrupt pop-out at `apart == 1.0`.
    state.switch_workspace(0);
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));
    if let Some(window) = state.shell.window_mut(front) {
        window.location = (0, 100).into();
    }
    state
        .shell
        .workspaces
        .row_mut(&output.name())
        .expect("row")
        .hold(0.99, false);
    let near_end = paint_elements(&mut state, &output, Instant::now());
    let screen = Rectangle::from_size((1280, 800).into());
    if let Some(pos) = surface_paint_pos(&near_end, state.shell.window(front).expect("front")) {
        let visible_w = near_end[pos]
            .area()
            .and_then(|area| area.intersection(screen))
            .map_or(0, |area| area.size.w);
        assert!(
            visible_w <= 20,
            "DepthPeel outgoing window at 99% must clip cleanly to incoming edge (<= 20px onscreen), got {visible_w}px"
        );
    }

    drop((state, event_loop));
    back_client.join().expect("back client");
    front_client.join().expect("front client");
    c2.join().expect("c2");
}

fn depth_peel_state(outputs: usize) -> (EventLoop<'static, State>, State) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let mut config = Config {
        backend: BackendKind::Headless { outputs },
        output_size: Some(Size::from((1280, 800))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    config.desktop.animations.enabled = true;
    config.desktop.animations.speed = 1.0;
    config.desktop.animations.style = crate::animation::MotionStyle::DepthPeel;
    config.desktop.look.border = Some(WindowBorder {
        width: 1,
        colors: None,
    });
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    (event_loop, state)
}

fn assert_surface_unclipped(
    elements: &[OutputElement],
    window: &crate::window::Window,
    label: &str,
) -> Rectangle<i32, Physical> {
    let pos = surface_paint_pos(elements, window).unwrap_or_else(|| panic!("{label}: not painted"));
    let el = &elements[pos];
    assert_eq!(
        el.area(),
        Some(el.geometry),
        "{label}: surface clipped (geometry={:?}, clip={:?})",
        el.geometry,
        el.clip
    );
    assert!(
        (el.alpha - 1.0).abs() < 1e-4,
        "{label}: expected opaque alpha=1.0, got {}",
        el.alpha
    );
    el.geometry
}

fn assert_window_unclipped_for_holds(
    state: &mut State,
    output: &Output,
    win_id: WindowId,
    holds: &[(f64, f64)],
    label: &str,
) {
    let area = output_area(output);
    let name = output.name();
    for &(hold_pos, apart) in holds {
        state
            .shell
            .workspaces
            .row_mut(&name)
            .expect("row")
            .hold(hold_pos, false);
        let els = paint_elements(state, output, Instant::now());
        let geom = assert_surface_unclipped(
            &els,
            state.shell.window(win_id).expect("win"),
            &format!("{name} {label} hold={hold_pos}"),
        );
        let clip_left = (apart * f64::from(area.size.w)).round() as i32;
        let clip_right = clip_left + area.size.w;
        assert!(
            geom.loc.x >= clip_left + 20 && geom.loc.x + geom.size.w <= clip_right - 20,
            "{name} {label} hold={hold_pos}: {geom:?} lacks workspace-center margin inside [{clip_left}, {clip_right}]"
        );
    }
}

fn verify_maximized_unclipped_on_output(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    output: &Output,
) -> thread::JoinHandle<()> {
    let area = output_area(output);
    state.shell.pointer = (f64::from(area.loc.x) + 100.0, 100.0).into();
    let (win_id, client) = spawn_window(state, event_loop, (640, 400), "Max");
    state.set_maximized(win_id, true);
    turn_until(state, event_loop, |state| {
        state
            .shell
            .window(win_id)
            .is_some_and(|w| w.maximized() && w.drawn_as_asked())
    });
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));
    assert_eq!(state.shell.window(win_id).expect("win").frame(), area);

    let name = output.name();
    state.shell.workspaces.grow_to(&name, 2);
    let ws1 = state.shell.workspaces.row(&name).expect("row").ids()[1];
    assert_window_unclipped_for_holds(
        state,
        output,
        win_id,
        &[(0.5, -0.5), (0.8, -0.8)],
        "forward",
    );

    // At 99% travel the scaled maximized window has already exited the output cleanly.
    state
        .shell
        .workspaces
        .row_mut(&name)
        .expect("row")
        .hold(0.99, false);
    let near_end = paint_elements(state, output, Instant::now());
    let screen = Rectangle::from_size(area.size.to_physical_precise_round(output.current_scale()));
    let visible_w = surface_paint_pos(&near_end, state.shell.window(win_id).expect("win"))
        .and_then(|pos| near_end[pos].area()?.intersection(screen))
        .map_or(0, |rect| rect.size.w);
    assert_eq!(visible_w, 0, "{name} maximized window still visible at 99%");

    state.shell.window_mut(win_id).expect("win").workspace = ws1;
    state.switch_workspace_to(ws1);
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));
    assert_window_unclipped_for_holds(state, output, win_id, &[(0.5, 0.5), (0.2, 0.8)], "reverse");
    client
}

#[test]
fn depth_peel_outgoing_maximized_window_stays_unclipped_across_directions_and_monitors() {
    use crate::settings::TileGaps;

    let (mut event_loop, mut state) = depth_peel_state(2);
    state.shell.desktop.behaviour.tile_gaps = TileGaps { inner: 0, outer: 0 };
    let outputs = state.shell.outputs.clone();
    assert_eq!(output_area(&outputs[0]).loc.x, 0);
    assert_eq!(output_area(&outputs[1]).loc.x, 1280);

    let clients: Vec<_> = outputs
        .iter()
        .map(|output| verify_maximized_unclipped_on_output(&mut state, &mut event_loop, output))
        .collect();
    drop((state, event_loop));
    for client in clients {
        client.join().expect("client");
    }
}

#[test]
fn depth_peel_side_by_side_tiled_windows_keep_zero_seam_gap_while_receding() {
    use crate::settings::TileGaps;

    let (mut event_loop, mut state) = depth_peel_state(1);
    let output = state.shell.outputs[0].clone();
    let name = output.name();
    state.shell.desktop.behaviour.tile_gaps = TileGaps { inner: 0, outer: 0 };

    let (left_id, left_client) = spawn_window(&mut state, &mut event_loop, (640, 800), "Left");
    let (right_id, right_client) = spawn_window(&mut state, &mut event_loop, (640, 800), "Right");
    state.tile(left_id, &output, Tile::LEFT);
    state.tile(right_id, &output, Tile::RIGHT);
    turn_until(&mut state, &mut event_loop, |state| {
        [left_id, right_id].into_iter().all(|id| {
            state
                .shell
                .window(id)
                .is_some_and(|w| w.asked_content().is_some() && w.drawn_as_asked())
        })
    });
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));
    state.shell.workspaces.grow_to(&name, 2);

    for hold_pos in [0.5, 0.8] {
        state
            .shell
            .workspaces
            .row_mut(&name)
            .expect("row")
            .hold(hold_pos, false);
        let els = paint_elements(&mut state, &output, Instant::now());
        let left =
            assert_surface_unclipped(&els, state.shell.window(left_id).expect("left"), "left");
        let right =
            assert_surface_unclipped(&els, state.shell.window(right_id).expect("right"), "right");
        assert_eq!(
            left.loc.x + left.size.w,
            right.loc.x,
            "seam gap at hold={hold_pos}"
        );
    }

    drop((state, event_loop));
    left_client.join().expect("left client");
    right_client.join().expect("right client");
}

#[test]
fn depth_peel_trailing_edge_floating_window_stays_unclipped() {
    let (mut event_loop, mut state) = depth_peel_state(1);
    let output = state.shell.outputs[0].clone();
    let name = output.name();
    let (win_id, client) = spawn_window(&mut state, &mut event_loop, (240, 300), "Edge");
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));

    let width = state.shell.window(win_id).expect("win").frame().size.w;
    state.shell.window_mut(win_id).expect("win").location = (1280 - width, 120).into();
    state.shell.workspaces.grow_to(&name, 2);
    let ws1 = state.shell.workspaces.row(&name).expect("row").ids()[1];
    assert_window_unclipped_for_holds(
        &mut state,
        &output,
        win_id,
        &[(0.5, -0.5), (0.8, -0.8)],
        "right-edge forward",
    );

    let win = state.shell.window_mut(win_id).expect("win");
    win.workspace = ws1;
    win.location = (0, 120).into();
    state.switch_workspace_to(ws1);
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));
    assert_window_unclipped_for_holds(
        &mut state,
        &output,
        win_id,
        &[(0.5, 0.5), (0.2, 0.8)],
        "left-edge reverse",
    );

    drop((state, event_loop));
    client.join().expect("client");
}

#[test]
fn depth_peel_canceled_swipe_keeps_z_order_and_scale_continuous() {
    use crate::animation::Spring;

    let (mut event_loop, mut state) = depth_peel_state(1);
    let output = state.shell.outputs[0].clone();
    let name = output.name();
    let (w1, c1) = spawn_window(&mut state, &mut event_loop, (480, 340), "WS0");
    state.shell.workspaces.grow_to(&name, 2);
    state.switch_workspace(1);
    let (w2, c2) = spawn_window(&mut state, &mut event_loop, (480, 340), "WS1");
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));
    state.switch_workspace(0);
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));

    let sample = |state: &mut State, at: Instant| {
        let els = paint_elements(state, &output, at);
        let p1 = surface_paint_pos(&els, state.shell.window(w1).expect("w1")).expect("w1");
        let p2 = surface_paint_pos(&els, state.shell.window(w2).expect("w2")).expect("w2");
        (p1, p2, els[p1].geometry.size.w, els[p2].geometry.size.w)
    };

    let now = Instant::now();
    state
        .shell
        .workspaces
        .row_mut(&name)
        .expect("row")
        .hold(0.35, false);
    let (p1_hold, p2_hold, w1_hold, w2_hold) = sample(&mut state, now);
    assert!(p2_hold < p1_hold && w1_hold < w2_hold);

    state
        .shell
        .workspaces
        .row_mut(&name)
        .expect("row")
        .let_go(0, 0.0, Spring::SMOOTH, now);
    let (p1_rel, p2_rel, w1_rel, w2_rel) = sample(&mut state, now);
    assert!(
        p2_rel < p1_rel,
        "canceled swipe popped WS0 ({p1_rel}) over WS1 ({p2_rel})"
    );
    assert_eq!((w1_rel, w2_rel), (w1_hold, w2_hold));

    let (p1_mid, p2_mid, w1_mid, w2_mid) = sample(&mut state, now + Duration::from_millis(40));
    assert!(p2_mid < p1_mid && w1_mid >= w1_hold && w1_mid < w2_mid);

    drop((state, event_loop));
    c1.join().expect("c1");
    c2.join().expect("c2");
}

#[test]
fn depth_peel_clips_overhanging_window_to_receding_workspace_edge() {
    let (mut event_loop, mut state) = depth_peel_state(1);
    let output = state.shell.outputs[0].clone();
    let area = output_area(&output);
    let name = output.name();
    let (win_id, client) = spawn_window(&mut state, &mut event_loop, (240, 200), "Overhang");
    state.shell.workspaces.grow_to(&name, 2);
    let visible_at_rest = 99;
    state.shell.window_mut(win_id).expect("win").location =
        (area.size.w - visible_at_rest, 120).into();
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));

    for hold_pos in [0.15, 0.4, 0.7] {
        state
            .shell
            .workspaces
            .row_mut(&name)
            .expect("row")
            .hold(hold_pos, false);
        let els = paint_elements(&mut state, &output, Instant::now());
        let pos = surface_paint_pos(&els, state.shell.window(win_id).expect("win"))
            .expect("overhanging window painted");
        let drawn = els[pos].area().expect("clipped surface area");
        assert!(
            drawn.size.w <= visible_at_rest,
            "hold {hold_pos}: visible width {} exceeded rest width {visible_at_rest} (geom={:?}, clip={:?})",
            drawn.size.w,
            els[pos].geometry,
            els[pos].clip
        );
    }

    drop((state, event_loop));
    client.join().expect("client");
}

struct WorkspaceSwitchFixture {
    event_loop: EventLoop<'static, State>,
    state: State,
    output: Output,
    w1: WindowId,
    w2: WindowId,
    c1: std::thread::JoinHandle<()>,
    c2: std::thread::JoinHandle<()>,
    start: Instant,
}

impl WorkspaceSwitchFixture {
    fn start(style: crate::animation::MotionStyle, speed: f64, titles: [&str; 2]) -> Self {
        let (mut event_loop, mut state, output) = headless_state();
        state.shell.desktop.animations.enabled = true;
        state.shell.desktop.animations.speed = speed;
        state.shell.desktop.animations.style = style;
        let (w1, c1) = spawn_window(&mut state, &mut event_loop, (480, 340), titles[0]);
        state.shell.workspaces.grow_to(&output.name(), 2);
        state.switch_workspace(1);
        let (w2, c2) = spawn_window(&mut state, &mut event_loop, (480, 340), titles[1]);
        state
            .shell
            .finish_animations(Instant::now() + Duration::from_secs(3));
        state.switch_workspace(0);
        state
            .shell
            .finish_animations(Instant::now() + Duration::from_secs(3));
        let start = Instant::now();
        state.switch_workspace_at(1, start);
        Self {
            event_loop,
            state,
            output,
            w1,
            w2,
            c1,
            c2,
            start,
        }
    }

    fn travel_pose(
        &self,
        win_id: WindowId,
        t: Instant,
        style: crate::animation::MotionStyle,
        frame: Rectangle<f64, Logical>,
    ) -> Option<Pose> {
        let win = self.state.shell.window(win_id).expect("win");
        let travel = self
            .state
            .shell
            .workspaces
            .window_travel(win, &self.output, t)?;
        let mut pose = Pose {
            frame,
            alpha: 1.0,
            round: 1.0,
            rotation: 0.0,
        };
        crate::render::window::travel::apply_workspace_travel(
            &mut pose,
            travel,
            style,
            0.5,
            output_area(&self.output).to_f64(),
        );
        Some(pose)
    }

    fn finish(self) {
        drop((self.state, self.event_loop));
        self.c1.join().expect("c1");
        self.c2.join().expect("c2");
    }
}

fn peak_magnetic_fan_bank(speed: f64) -> (f64, f64) {
    use crate::animation::MotionStyle;

    let fixture = WorkspaceSwitchFixture::start(MotionStyle::MagneticFan, speed, ["MF1", "MF2"]);
    let row = fixture
        .state
        .shell
        .workspaces
        .row(&fixture.output.name())
        .expect("row");
    let frame = Rectangle::new((100.0, 100.0).into(), (600.0, 400.0).into());
    let (mut max_out, mut max_in) = (0.0_f64, 0.0_f64);
    let (mut sign_out, mut sign_in) = (0.0_f64, 0.0_f64);
    for step in 1..=240 {
        // Scale the sample step by 1 / speed so fast switches sample the same spring phases.
        let t = fixture.start + Duration::from_secs_f64((f64::from(step) * 0.002) / speed);
        let pos = row.position(t).unwrap_or(1.0);
        assert!(
            pos <= 1.0 + 1e-4,
            "MagneticFan slide must stay critically damped with zero edge overshoot (pos={pos})"
        );
        for (win_id, is_out) in [(fixture.w1, true), (fixture.w2, false)] {
            let Some(pose) = fixture.travel_pose(win_id, t, MotionStyle::MagneticFan, frame) else {
                continue;
            };
            let deg = pose.rotation.to_degrees();
            if is_out && deg.abs() > max_out {
                (max_out, sign_out) = (deg.abs(), deg.signum());
            } else if !is_out && deg.abs() > max_in {
                (max_in, sign_in) = (deg.abs(), deg.signum());
            }
        }
    }
    assert_eq!(
        sign_out, sign_in,
        "MagneticFan outgoing ({sign_out}) and incoming ({sign_in}) must bank in the same direction"
    );
    fixture.finish();
    (max_out, max_in)
}

#[test]
fn magnetic_fan_workspace_switch_banks_consistently_and_speed_invariantly() {
    let (out_1x, in_1x) = peak_magnetic_fan_bank(1.0);
    let (out_fast, in_fast) = peak_magnetic_fan_bank(1.72);
    assert!(
        (1.8..=2.85).contains(&out_1x) && (1.8..=2.85).contains(&in_1x),
        "MagneticFan bank must stay unmistakable (~2.6 deg) and clamped <= 2.8 deg: out={out_1x:.2}, in={in_1x:.2}"
    );
    assert!(
        (out_1x - out_fast).abs() <= 0.15 && (in_1x - in_fast).abs() <= 0.15,
        "MagneticFan bank must remain speed-invariant across 1.0x ({out_1x:.2}/{in_1x:.2}) and 1.72x ({out_fast:.2}/{in_fast:.2})"
    );
}

#[test]
fn stack_lift_workspace_switch_insets_and_lifts_without_clipping() {
    use crate::animation::MotionStyle;

    let fixture = WorkspaceSwitchFixture::start(MotionStyle::StackLift, 1.0, ["SL1", "SL2"]);
    let base_frame = Rectangle::new((0.0, 0.0).into(), (1280.0, 720.0).into());
    let base_center_y = base_frame.loc.y + base_frame.size.h * 0.5;
    let mut min_scale = 1.0_f64;
    let mut min_center_dy = 0.0_f64;
    for step in 1..=240 {
        let t = fixture.start + Duration::from_millis(step * 2);
        for win_id in [fixture.w1, fixture.w2] {
            let Some(pose) = fixture.travel_pose(win_id, t, MotionStyle::StackLift, base_frame)
            else {
                continue;
            };
            assert_eq!(pose.rotation, 0.0, "StackLift must not rotate windows");
            assert!(
                pose.frame.loc.y >= 0.0,
                "StackLift maximized window top edge must stay inside workspace clip (got {})",
                pose.frame.loc.y
            );
            min_scale = min_scale.min(pose.frame.size.w / base_frame.size.w);
            let center_dy = (pose.frame.loc.y + pose.frame.size.h * 0.5) - base_center_y;
            min_center_dy = min_center_dy.min(center_dy);
        }
    }
    assert!(
        min_scale <= 0.96,
        "StackLift must visibly inset windows mid-flight (<= 0.96x), got {min_scale:.4}"
    );
    assert!(
        min_center_dy <= -8.0,
        "StackLift must lift window center visibly upward mid-flight, got {min_center_dy:.2}"
    );
    fixture.finish();
}

struct SubClient {
    compositor: Option<WlCompositor>,
    subcompositor: Option<wayland_client::protocol::wl_subcompositor::WlSubcompositor>,
    shm: Option<WlShm>,
    wm_base: Option<XdgWmBase>,
    configured: bool,
}

impl Dispatch<WlRegistry, GlobalListContents> for SubClient {
    fn event(
        state: &mut Self,
        reg: &WlRegistry,
        event: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wayland_client::protocol::wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor = Some(reg.bind(name, version.min(6), qh, ()));
                }
                "wl_subcompositor" => {
                    state.subcompositor = Some(reg.bind(name, version.min(1), qh, ()));
                }
                "wl_shm" => state.shm = Some(reg.bind(name, version.min(1), qh, ())),
                "xdg_wm_base" => state.wm_base = Some(reg.bind(name, version.min(6), qh, ())),
                _ => {}
            }
        }
    }
}

wayland_client::delegate_noop!(SubClient: ignore WlCompositor);
wayland_client::delegate_noop!(SubClient: ignore wayland_client::protocol::wl_subcompositor::WlSubcompositor);
wayland_client::delegate_noop!(SubClient: ignore WlSurface);
wayland_client::delegate_noop!(SubClient: ignore wayland_client::protocol::wl_subsurface::WlSubsurface);
wayland_client::delegate_noop!(SubClient: ignore WlShm);
wayland_client::delegate_noop!(SubClient: ignore WlShmPool);
wayland_client::delegate_noop!(SubClient: ignore WlBuffer);
wayland_client::delegate_noop!(SubClient: ignore XdgToplevel);

impl Dispatch<XdgWmBase, ()> for SubClient {
    fn event(
        _: &mut Self,
        wm: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for SubClient {
    fn event(
        state: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            state.configured = true;
        }
    }
}

fn spawn_csd_subsurface_client(stream: UnixStream) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let conn = Connection::from_socket(stream).expect("conn");
        let (globals, mut queue) = registry_queue_init::<SubClient>(&conn).expect("reg");
        let qh = queue.handle();
        let mut client = SubClient {
            compositor: globals.bind(&qh, 1..=6, ()).ok(),
            subcompositor: globals.bind(&qh, 1..=1, ()).ok(),
            shm: globals.bind(&qh, 1..=1, ()).ok(),
            wm_base: globals.bind(&qh, 1..=6, ()).ok(),
            configured: false,
        };
        let comp = client.compositor.clone().expect("comp");
        let subcomp = client.subcompositor.clone().expect("subcomp");
        let shm = client.shm.clone().expect("shm");
        let wm = client.wm_base.clone().expect("wm");
        let root = comp.create_surface(&qh, ());
        let xdg = wm.get_xdg_surface(&root, &qh, ());
        let _top = xdg.get_toplevel(&qh, ());
        let sub_s = comp.create_surface(&qh, ());
        let sub = subcomp.get_subsurface(&sub_s, &root, &qh, ());
        sub.set_position(24, 24);
        root.commit();
        while !client.configured {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let make_buf = |w: i32, h: i32| {
            let mut file = tempfile::tempfile().expect("tmp");
            file.write_all(&vec![0xffu8; (w * h * 4) as usize])
                .expect("write");
            let pool = shm.create_pool(file.as_fd(), w * h * 4, &qh, ());
            let buf = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, &qh, ());
            (file, pool, buf)
        };
        let sub_buf = make_buf(100, 80);
        sub_s.attach(Some(&sub_buf.2), 0, 0);
        sub_s.commit();
        let root_buf = make_buf(348, 248);
        root.attach(Some(&root_buf.2), 0, 0);
        xdg.set_window_geometry(24, 24, 300, 200);
        root.commit();
        let _ = queue.roundtrip(&mut client);
        while queue.blocking_dispatch(&mut client).is_ok() {}
    })
}

#[test]
fn extending_subsurface_check_applies_csd_surface_offset() {
    let (mut event_loop, mut state, _output) = headless_state();
    let (server, client_stream) = UnixStream::pair().expect("socket pair");
    state.add_client(server);
    let handle = spawn_csd_subsurface_client(client_stream);

    turn_until(&mut state, &mut event_loop, |state| {
        state.shell.windows.first().is_some_and(|w| w.mapped)
    });
    let window = &state.shell.windows[0];
    let geometry = window.geometry();
    assert_eq!(geometry.loc, Point::from((24, 24)));
    let surface_offset = Point::default() - geometry.loc;
    assert!(
        !super::super::window::has_extending_subsurface(
            window.wl_surface(),
            surface_offset,
            geometry.size,
        ),
        "interior subsurface aligned with CSD geometry.loc must not be treated as extending"
    );
    assert!(
        super::super::window::has_extending_subsurface(
            window.wl_surface(),
            Point::from((-40, -40)),
            geometry.size,
        ),
        "subsurface extending before geometry.loc under larger CSD offset must be preserved"
    );
    drop((state, event_loop));
    let _ = handle.join();
}

#[test]
fn overview_click_exit_clears_stale_title_pill_when_choosing_other_window() {
    let (mut event_loop, mut state, output) = headless_state();
    state.shell.desktop.animations.enabled = true;
    state.shell.desktop.animations.speed = 1.0;

    let (a_id, a_client) = spawn_window(&mut state, &mut event_loop, (480, 340), "Window Alpha");
    let (b_id, b_client) = spawn_window(&mut state, &mut event_loop, (480, 340), "Window Beta");
    state.focus(Some(b_id));

    state.open_overview();
    assert_eq!(
        state
            .shell
            .overview
            .as_ref()
            .and_then(crate::overview::Overview::selected),
        Some(b_id)
    );
    let title_pill_id = state.shell.overview.as_ref().expect("overview").title_pill;
    let open_els = paint_elements(
        &mut state,
        &output,
        Instant::now() + Duration::from_millis(200),
    );
    assert!(
        open_els.iter().any(|el| el.id == title_pill_id),
        "selected card should show title pill while Overview is open"
    );

    // Click unfocused card A to exit Overview: old card B's title pill must not
    // linger beneath B during the exit animation.
    state.close_overview(Some(a_id));
    assert_eq!(
        state
            .shell
            .overview
            .as_ref()
            .and_then(crate::overview::Overview::title_window),
        None,
        "choosing another card must clear the previously selected card's title_window"
    );
    let exit_els = paint_elements(
        &mut state,
        &output,
        Instant::now() + Duration::from_millis(60),
    );
    assert!(
        exit_els.iter().all(|el| el.id != title_pill_id),
        "stale title pill must not paint during Overview click-exit onto another card"
    );

    drop((state, event_loop));
    a_client.join().expect("a client");
    b_client.join().expect("b client");
}

#[test]
fn entering_overview_clears_active_theme_fade_snapshot() {
    let (mut event_loop, mut state, output) = headless_state();
    state.shell.desktop.animations.enabled = true;
    state.shell.desktop.animations.speed = 1.0;

    let (_win_id, client) = spawn_window(&mut state, &mut event_loop, (480, 340), "Fade Test");
    state.hold_pictures();
    assert!(
        state.shell.theme_fade.is_some(),
        "hold_pictures must install an active theme_fade snapshot"
    );
    let fade_ids: Vec<scene::Id> = state
        .shell
        .theme_fade
        .as_ref()
        .expect("theme_fade")
        .pictures
        .iter()
        .map(|pic| pic.id)
        .collect();
    assert_ne!(fade_ids.len(), 0);

    state.open_overview();
    assert!(
        state.shell.theme_fade.is_none(),
        "entering Overview must clear any active theme_fade snapshot"
    );
    let els = paint_elements(
        &mut state,
        &output,
        Instant::now() + Duration::from_millis(60),
    );
    assert!(
        els.iter().all(|el| !fade_ids.contains(&el.id)),
        "frozen theme_fade picture must not paint over live Overview"
    );

    drop((state, event_loop));
    client.join().expect("client");
}

struct CanvasTestClient {
    size: (u32, u32),
    surface: Option<WlSurface>,
    canvas: Option<meridian_protocols::canvas::client::meridian_canvas_v1::MeridianCanvasV1>,
    committed: bool,
}

impl Dispatch<WlRegistry, GlobalListContents> for CanvasTestClient {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

wayland_client::delegate_noop!(CanvasTestClient: ignore WlCompositor);
wayland_client::delegate_noop!(CanvasTestClient: ignore WlSurface);
wayland_client::delegate_noop!(CanvasTestClient: ignore XdgToplevel);
wayland_client::delegate_noop!(
    CanvasTestClient: ignore meridian_protocols::canvas::client::meridian_canvas_manager_v1::MeridianCanvasManagerV1
);
wayland_client::delegate_noop!(
    CanvasTestClient: ignore meridian_protocols::canvas::client::meridian_canvas_v1::MeridianCanvasV1
);

impl Dispatch<XdgWmBase, ()> for CanvasTestClient {
    fn event(
        _: &mut Self,
        wm: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for CanvasTestClient {
    fn event(
        client: &mut Self,
        xdg_surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        conn: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
            if !client.committed
                && let (Some(surface), Some(canvas)) = (&client.surface, &client.canvas)
            {
                canvas.edit(two_panel_canvas_edits(client.size.0, client.size.1));
                surface.commit();
                let _ = conn.flush();
                client.committed = true;
            }
        }
    }
}

fn two_panel_canvas_edits(width: u32, height: u32) -> Vec<u8> {
    use meridian_canvas::{Edit, Group, NodeData, NodeId, Rect, Rectangle as Filled};

    let id = |n| NodeId(std::num::NonZeroU32::new(n).expect("non-zero node id"));
    let half_w = width as f32 * 0.5;
    let full_h = height as f32;
    let panel = |x: f32, color: [f32; 4]| {
        NodeData::Rectangle(Filled {
            rect: Rect {
                x,
                y: 0.0,
                width: half_w,
                height: full_h,
            },
            radii: [0.0; 4],
            color,
            bottom: None,
            border: None,
        })
    };
    let edits = [
        Edit::Size { width, height },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: panel(0.0, [0.9, 0.2, 0.2, 1.0]),
        },
        Edit::Node {
            id: id(3),
            node: panel(half_w, [0.2, 0.3, 0.9, 1.0]),
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2), id(3)],
        },
        Edit::Root(Some(id(1))),
    ];
    let mut bytes = Vec::new();
    for edit in edits {
        edit.write(&mut bytes);
    }
    bytes
}

fn spawn_canvas_window(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    size: (u32, u32),
) -> (WindowId, thread::JoinHandle<()>) {
    use meridian_protocols::canvas::client::meridian_canvas_manager_v1::MeridianCanvasManagerV1;

    let before = state.shell.windows.len();
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<CanvasTestClient>(&conn).expect("reg");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 4..=6, ()).expect("wl_compositor");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let manager: MeridianCanvasManagerV1 = globals
            .bind(&qh, 1..=18, ())
            .expect("meridian_canvas_manager_v1");
        let surface = compositor.create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg.get_toplevel(&qh, ());
        let canvas = manager.get_canvas(&surface, &qh, ());
        surface.commit();
        let _ = conn.flush();
        let mut data = CanvasTestClient {
            size,
            surface: Some(surface),
            canvas: Some(canvas),
            committed: false,
        };
        while queue.blocking_dispatch(&mut data).is_ok() {}
        drop((toplevel, xdg, wm_base, manager));
    });
    turn_until(state, event_loop, |state| {
        state.shell.windows.len() > before && state.shell.windows[before].mapped
    });
    (state.shell.windows[before].id, handle)
}

fn canvas_backing_texture_size(
    elements: &[OutputElement],
    window: &crate::window::Window,
) -> (u32, u32) {
    let inner_pos = elements
        .iter()
        .position(|el| el.id == window.ids.inner_rim)
        .expect("window inner_rim emitted");
    let outer_pos = elements
        .iter()
        .position(|el| el.id == window.ids.outer_rim)
        .expect("window outer_rim emitted");
    elements[inner_pos + 1..outer_pos]
        .iter()
        .rev()
        .filter(|el| !window.ids.buttons.contains(&el.id))
        .find_map(|el| match &el.draw {
            Draw::Texture(sampled)
            | Draw::Effect {
                input: scene::Input::Texture(sampled),
                ..
            } => Some(sampled.image.size()),
            _ => None,
        })
        .expect("stretched canvas texture emitted")
}

fn spawn_half_res_overview_scene() -> (
    EventLoop<'static, State>,
    State,
    Output,
    WindowId,
    Vec<thread::JoinHandle<()>>,
) {
    let (mut event_loop, mut state, output) = headless_state();
    state.shell.desktop.animations.enabled = true;
    state.shell.desktop.animations.speed = 1.0;

    let (canvas_id, canvas_client) = spawn_canvas_window(&mut state, &mut event_loop, (800, 600));
    let mut clients = vec![canvas_client];
    for idx in 0..5 {
        let (_, client) = spawn_window(
            &mut state,
            &mut event_loop,
            (800, 600),
            &format!("Other {idx}"),
        );
        clients.push(client);
    }
    for window in &mut state.shell.windows {
        window.motion = None;
    }
    state.focus(Some(canvas_id));
    (event_loop, state, output, canvas_id, clients)
}

fn assert_canvas_backing_size(
    state: &mut State,
    output: &Output,
    canvas_id: WindowId,
    at: Instant,
    expected: (u32, u32),
    label: &str,
) {
    let els = paint_elements(state, output, at);
    let actual = canvas_backing_texture_size(&els, state.shell.window(canvas_id).expect("canvas"));
    assert_eq!(actual, expected, "{label}");
}

fn assert_exit_tail_full_resolution(
    state: &mut State,
    output: &Output,
    canvas_id: WindowId,
    real: Rectangle<i32, Logical>,
    exit_start: Instant,
) {
    for ms in [150, 300] {
        let at = exit_start + Duration::from_millis(ms);
        let overview = state.shell.overview.as_ref().expect("overview closing");
        assert!(!overview.over(at), "overview still settling at +{ms}ms");
        let win = state.shell.window(canvas_id).expect("canvas");
        let pose = overview.pose(canvas_id, at, win.pose(at)).expect("pose");
        assert!(
            pose.frame.size.w / f64::from(real.size.w) > 0.55
                && pose.frame.size.w < f64::from(real.size.w) - 0.5,
            "exit +{ms}ms pose must be expanding above 0.55x: {:?}",
            pose.frame.size
        );
        assert_canvas_backing_size(
            state,
            output,
            canvas_id,
            at,
            (800, 600),
            &format!("exit +{ms}ms must render full resolution"),
        );
    }
}

#[test]
fn overview_exit_restores_full_resolution_for_half_res_canvas_cards() {
    let (event_loop, mut state, output, canvas_id, clients) = spawn_half_res_overview_scene();
    let real = state.shell.window(canvas_id).expect("canvas").frame();

    state.open_overview();
    let card_scale = state
        .shell
        .overview
        .as_ref()
        .and_then(|o| o.card_scale(canvas_id, real))
        .expect("card scale");
    assert!(card_scale <= 0.55, "expected half-res card: {card_scale}");

    let open_start = Instant::now();
    for ms in [160, 400] {
        assert_canvas_backing_size(
            &mut state,
            &output,
            canvas_id,
            open_start + Duration::from_millis(ms),
            (400, 300),
            &format!("enter +{ms}ms must bake half resolution"),
        );
    }

    // Advance to fully spread before closing so exit channels launch from p = 1.0.
    state.overview_hold(1.0);
    state.close_overview(Some(canvas_id));
    let exit_start = Instant::now();
    assert_exit_tail_full_resolution(&mut state, &output, canvas_id, real, exit_start);

    state
        .shell
        .finish_animations(exit_start + Duration::from_secs(3));
    assert!(state.shell.overview.is_none());

    state.open_overview();
    for (hold, expected, label) in [
        (0.15, (800, 600), "scrubbing above 0.55x renders full res"),
        (0.98, (400, 300), "scrubbing below 0.55x keeps half res"),
    ] {
        state.overview_hold(hold);
        assert_canvas_backing_size(
            &mut state,
            &output,
            canvas_id,
            Instant::now(),
            expected,
            label,
        );
    }

    drop((state, event_loop));
    for client in clients {
        client.join().expect("client");
    }
}
