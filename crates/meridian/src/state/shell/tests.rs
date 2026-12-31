use std::time::{Duration, Instant};

use super::UNTIL_DRAWN;
use crate::{
    outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with},
    window::WindowId,
};

fn mapped_window() -> (
    calloop::EventLoop<'static, crate::state::State>,
    crate::state::State,
    MappedHarness,
    WindowId,
) {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), true);
    let (client, ids) =
        MappedHarness::spawn(&mut state, &mut event_loop, vec![TestWindowSpec::default()]);
    // Let initial focus and appear animations settle so only reshape_from/until_drawn remain.
    if let Some(window) = state.shell.window_mut(ids[0]) {
        window.in_use = crate::animation::Animated::at(1.0);
        window.motion = None;
    }
    (event_loop, state, client, ids[0])
}

#[test]
fn reshape_wait_and_until_drawn_do_not_spin_animating_and_schedule_deadline() {
    let (_event_loop, mut state, _client, id) = mapped_window();
    let since = Instant::now();
    let pose = state.shell.window(id).expect("window").rest_pose();

    state.shell.window_mut(id).expect("window").reshape_from = Some((pose, since));
    assert!(
        !state.shell.animating(),
        "waiting on reshape_from must not spin Shell::animating()"
    );
    assert!(
        state.shell.settling(),
        "waiting on reshape_from must keep Shell::settling() true"
    );
    assert_eq!(
        state.shell.next_show_at(since),
        Some(since + UNTIL_DRAWN),
        "reshape_from must schedule one deadline wakeup at since + UNTIL_DRAWN"
    );
    state.shell.finish_animations(since + UNTIL_DRAWN);
    let window = state.shell.window(id).expect("window");
    assert!(
        window.reshape_from.is_none(),
        "reshape_from must play at the exact UNTIL_DRAWN deadline"
    );
    assert!(window.motion.is_some());

    let until_since = since + Duration::from_secs(2);
    let window = state.shell.window_mut(id).expect("window");
    window.motion = None;
    window.until_drawn = Some((pose, until_since));
    assert!(
        !state.shell.animating(),
        "waiting on until_drawn must not spin Shell::animating()"
    );
    assert!(state.shell.settling());
    assert_eq!(
        state.shell.next_show_at(until_since),
        Some(until_since + UNTIL_DRAWN),
        "until_drawn must schedule one deadline wakeup at since + UNTIL_DRAWN"
    );
    state.shell.finish_animations(until_since + UNTIL_DRAWN);
    assert!(
        state
            .shell
            .window(id)
            .expect("window")
            .until_drawn
            .is_none(),
        "until_drawn must expire at the exact UNTIL_DRAWN deadline"
    );
}

fn encode_edits(edits: &[meridian_canvas::Edit]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for edit in edits {
        edit.write(&mut bytes);
    }
    bytes
}

fn attach_canvas(
    state: &mut crate::state::State,
    harness: &crate::canvas::tests::CanvasHarness,
    surface: &wayland_server::protocol::wl_surface::WlSurface,
    resources: std::sync::Arc<crate::canvas::Shared>,
    edits: &[meridian_canvas::Edit],
) {
    let bytes = encode_edits(edits);
    let animations = state.shell.desktop.animations;
    crate::compositor::with_states(surface, |states| {
        crate::canvas::queue_attach_for_test(states, harness.canvas(), resources, bytes);
    });
    crate::scene::committed(
        surface,
        1.0,
        animations,
        &mut state.backend.gpu_mut().renderer,
    );
    if !state.shell.canvases.contains(surface) {
        state.shell.canvases.push(surface.clone());
    }
}

fn apply_canvas(
    state: &mut crate::state::State,
    surface: &wayland_server::protocol::wl_surface::WlSurface,
    edits: &[meridian_canvas::Edit],
) {
    let bytes = encode_edits(edits);
    let animations = state.shell.desktop.animations;
    crate::compositor::with_states(surface, |states| {
        crate::canvas::queue_edits_for_test(states, bytes);
    });
    crate::scene::committed(
        surface,
        1.0,
        animations,
        &mut state.backend.gpu_mut().renderer,
    );
}

fn test_node_id(n: u32) -> meridian_canvas::NodeId {
    meridian_canvas::NodeId(std::num::NonZeroU32::new(n).expect("nonzero"))
}

fn spinner_edits(width: u32, height: u32) -> Vec<meridian_canvas::Edit> {
    use meridian_canvas::{Edit, Group, NodeData, Rect, Spinner};

    let (root_id, spin_id) = (test_node_id(1), test_node_id(2));
    vec![
        Edit::Size { width, height },
        Edit::Node {
            id: root_id,
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: spin_id,
            node: NodeData::Spinner(Spinner {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 24.0,
                    height: 24.0,
                },
                color: [1.0, 1.0, 1.0, 1.0],
            }),
        },
        Edit::Children {
            group: root_id,
            children: vec![spin_id],
        },
        Edit::Root(Some(root_id)),
    ]
}

fn opaque_image_canvas(
    state: &mut crate::state::State,
    harness: &crate::canvas::tests::CanvasHarness,
    surface: &wayland_server::protocol::wl_surface::WlSurface,
    (width, height): (u32, u32),
) {
    use meridian_canvas::{Edit, Image, ImageId, NodeData, Rect, Transform};

    let resources = crate::canvas::tests::CanvasHarness::shared();
    let opaque_tex = state
        .backend
        .gpu_mut()
        .renderer
        .import_memory(
            vec![0xFF_u8; 64 * 64 * 4].as_slice(),
            u32::from_le_bytes(*b"XR24"),
            (64, 64),
            64 * 4,
            false,
        )
        .expect("opaque texture");
    resources.get().borrow_mut().set_image(
        10,
        crate::render::canvas::model::Image {
            texture: opaque_tex,
            held: None,
            content: None,
        },
    );
    let n1 = test_node_id(1);
    attach_canvas(
        state,
        harness,
        surface,
        resources,
        &[
            Edit::Size { width, height },
            Edit::Node {
                id: n1,
                node: NodeData::Image(Image {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: width as f32,
                        height: height as f32,
                    },
                    image: ImageId(10),
                    source: None,
                    radii: [0.0; 4],
                    blocks: 0,
                    transform: Transform::Normal,
                    tint: None,
                }),
            },
            Edit::Root(Some(n1)),
        ],
    );
}

#[test]
fn hidden_canvas_animations_do_not_spin_animating_and_schedule_one_shot_settle() {
    use meridian_canvas::{Animation, Channel, Curve, Edit};

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), true);
    state.shell.desktop.animations.enabled = true;
    let (_client, ids) =
        MappedHarness::spawn(&mut state, &mut event_loop, vec![TestWindowSpec::default()]);
    let id = ids[0];
    if let Some(window) = state.shell.window_mut(id) {
        window.in_use = crate::animation::Animated::at(1.0);
        window.motion = None;
    }
    let surface = state.shell.window(id).expect("window").wl_surface().clone();
    let harness = crate::canvas::tests::CanvasHarness::new();
    attach_canvas(
        &mut state,
        &harness,
        &surface,
        crate::canvas::tests::CanvasHarness::shared(),
        &spinner_edits(300, 200),
    );
    assert!(state.shell.canvases_animating());

    let output_name = state.shell.outputs[0].name();
    state.shell.workspaces.grow_to(&output_name, 2);
    state.switch_workspace(1);
    state
        .shell
        .workspaces
        .finish_slides(Instant::now() + Duration::from_secs(5));
    assert!(!state.shell.canvases_animating());

    apply_canvas(
        &mut state,
        &surface,
        &[Edit::Animate(Animation {
            node: test_node_id(1),
            channel: Channel::Opacity,
            target: [0.5, 0.0, 0.0, 0.0],
            velocity: None,
            curve: Curve::Spring { response: 0.08 },
            cookie: 99,
        })],
    );
    let now = Instant::now();
    assert!(!state.shell.canvases_animating());
    assert!(!state.shell.canvases_settling());
    let settle_at = state
        .shell
        .next_show_at(now)
        .expect("hidden canvas cookie animation must schedule a one-shot wakeup");
    assert!(settle_at >= now);

    state.switch_workspace(0);
    state
        .shell
        .workspaces
        .finish_slides(now + Duration::from_secs(5));
    assert!(state.shell.canvases_animating());

    state.shell.window_mut(id).expect("window").minimized = true;
    assert!(!state.shell.canvases_animating());
    assert!(state.shell.next_show_at(now).is_some());

    state.shell.window_mut(id).expect("window").minimized = false;
    assert!(state.shell.canvases_animating());
    let output = state.shell.outputs[0].clone();
    state.shell.unlit.push(output);
    assert!(!state.shell.canvases_animating());
    assert!(state.shell.next_show_at(now).is_some());

    state.settle_canvases(settle_at + Duration::from_millis(1));
    assert_eq!(
        state
            .shell
            .next_show_at(settle_at + Duration::from_millis(1)),
        None
    );
}

fn behind_window_glass_edits() -> Vec<meridian_canvas::Edit> {
    use meridian_canvas::{Contrast, Edit, Glass, Group, NodeData, Rect};

    let (n1, n2, n3) = (test_node_id(1), test_node_id(2), test_node_id(3));
    vec![
        Edit::Node {
            id: n2,
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 200.0,
                    height: 200.0,
                },
                radii: [0.0; 4],
                opacity: 0.2,
                contrast: Contrast::None,
                frost: 4,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window: true,
            }),
        },
        Edit::Node {
            id: n3,
            node: NodeData::Group(Group::default()),
        },
        Edit::Root(Some(n3)),
        Edit::Children {
            group: n3,
            children: vec![n1, n2],
        },
    ]
}

#[test]
fn fullscreen_opaque_canvas_covers_lower_window_and_skips_wallpaper() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), true);
    let output = state.shell.outputs[0].clone();
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "lower",
                size: (400, 300),
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "cover",
                size: (800, 600),
                ..TestWindowSpec::default()
            },
        ],
    );
    let (lower_id, cover_id) = (ids[0], ids[1]);
    state.arrange(cover_id, crate::tiling::Fit::Floating, Some(output.clone()));
    for id in [lower_id, cover_id] {
        if let Some(window) = state.shell.window_mut(id) {
            window.in_use = crate::animation::Animated::at(1.0);
            window.motion = None;
            window.reshape_from = None;
            window.until_drawn = None;
            window.reshaped = None;
        }
    }

    let lower_surface = state
        .shell
        .window(lower_id)
        .expect("lower")
        .wl_surface()
        .clone();
    let cover_surface = state
        .shell
        .window(cover_id)
        .expect("cover")
        .wl_surface()
        .clone();
    let harness = crate::canvas::tests::CanvasHarness::new();
    let now = Instant::now();
    attach_canvas(
        &mut state,
        &harness,
        &lower_surface,
        crate::canvas::tests::CanvasHarness::shared(),
        &spinner_edits(400, 300),
    );
    opaque_image_canvas(&mut state, &harness, &cover_surface, (800, 600));

    let mut panes = crate::render::glass::Panes::default();
    let painted = state.backend.gpu_mut().output_elements(
        &output,
        &crate::render::target::Target::SDR,
        &mut state.shell,
        now,
        false,
        &mut panes,
    );
    assert_eq!(painted.wallpaper, painted.elements.len());
    let cover_win = state.shell.window(cover_id).expect("cover");
    let lower_win = state.shell.window(lower_id).expect("lower");
    assert!(crate::layers::drawn_opaque(cover_win));
    assert!(state.shell.covered(lower_win));
    assert!(!state.shell.canvases_animating());

    apply_canvas(&mut state, &cover_surface, &behind_window_glass_edits());
    let painted = state.backend.gpu_mut().output_elements(
        &output,
        &crate::render::target::Target::SDR,
        &mut state.shell,
        now,
        false,
        &mut panes,
    );
    assert!(painted.wallpaper < painted.elements.len());
    let cover_win = state.shell.window(cover_id).expect("cover");
    let lower_win = state.shell.window(lower_id).expect("lower");
    assert!(!crate::layers::drawn_opaque(cover_win));
    assert!(!state.shell.covered(lower_win));
    assert!(state.shell.canvases_animating());
}
