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
    assert!(
        !has_chrome(&painted.elements, lower),
        "floating window covered behind a tiled window at rest must emit zero border or shadow"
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
