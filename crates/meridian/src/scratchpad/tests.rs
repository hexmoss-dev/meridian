use crate::{
    outputs::{
        Setting,
        tests::{MappedHarness, TestWindowSpec, headless_state_with},
    },
    workspaces::SCRATCHPAD,
};

#[test]
fn disabling_scratchpad_output_clears_scratchpad_state() {
    let (mut event_loop, mut state) = headless_state_with(2, (800, 600), false);
    let second = state.shell.outputs[1].clone();
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.One",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Two",
                ..TestWindowSpec::default()
            },
        ],
    );
    state.focus(Some(ids[1]));
    state.move_to_scratchpad();
    state.show_scratchpad(&second);
    assert_eq!(
        state.shell.workspaces.scratchpad(),
        Some(second.name().as_str())
    );

    state
        .configure_outputs(vec![(second, Setting::Disabled)], false)
        .expect("disable second output");

    assert_eq!(state.shell.workspaces.scratchpad(), None);
    assert!(!state.shell.workspaces.is_active(SCRATCHPAD));
    assert!(!state.desktop_out_of_reach());
    drop(client);
}

#[test]
fn move_to_scratchpad_floats_fitted_windows_and_moves_modal_parent_family() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.Maximized",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Parent",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Modal",
                parent: Some(1),
                modal: true,
                ..TestWindowSpec::default()
            },
        ],
    );
    let max_id = ids[0];
    let parent_id = ids[1];
    let modal_id = ids[2];

    state.focus(Some(max_id));
    state.set_maximized(max_id, true);
    assert!(state.shell.window(max_id).expect("maximized").fitted());
    state.move_to_scratchpad();
    let moved = state.shell.window(max_id).expect("moved");
    assert_eq!(moved.workspace, SCRATCHPAD);
    assert!(
        !moved.fitted(),
        "moving a maximized window to scratchpad must float it"
    );

    state.focus(Some(modal_id));
    assert_eq!(state.focused(), Some(modal_id));
    state.move_to_scratchpad();
    assert_eq!(
        state.shell.window(parent_id).expect("parent").workspace,
        SCRATCHPAD,
        "moving an attached modal to scratchpad must move its root parent too"
    );
    assert_eq!(
        state.shell.window(modal_id).expect("modal").workspace,
        SCRATCHPAD
    );

    drop(client);
}

#[test]
fn closing_last_unfocused_scratchpad_window_hides_scratchpad() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let output = state.shell.outputs[0].clone();
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.Desktop",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Scratch",
                ..TestWindowSpec::default()
            },
        ],
    );
    let scratch_id = ids[1];
    state.focus(Some(scratch_id));
    state.move_to_scratchpad();
    state.show_scratchpad(&output);
    assert_eq!(
        state.shell.workspaces.scratchpad(),
        Some(output.name().as_str())
    );

    let surface = state
        .shell
        .window_mut(scratch_id)
        .map(|window| {
            window.activated = false;
            window.wl_surface().clone()
        })
        .expect("scratchpad window");
    state.remove_window(&surface);

    assert_eq!(
        state.shell.workspaces.scratchpad(),
        None,
        "closing the sole unfocused scratchpad window must hide the empty scratchpad"
    );
    drop(client);
}

fn sample_scratchpad_enter(
    state: &crate::state::State,
    start: std::time::Instant,
    base_frame: crate::geometry::Rectangle<f64, crate::geometry::Logical>,
) -> (f64, f64, f64, f64) {
    use std::time::Duration;

    use crate::{animation::Pose, workspaces::apply_scratchpad_pose};

    let base_center_y = base_frame.loc.y + base_frame.size.h * 0.5;
    let (mut min_scale, mut max_scale) = (1.0_f64, 1.0_f64);
    let (mut min_center_dy, mut max_rot_deg) = (0.0_f64, 0.0_f64);
    for ms in (0..=420).step_by(10) {
        let t = start + Duration::from_millis(ms);
        let sp = state
            .shell
            .workspaces
            .scratchpad_pose(t)
            .expect("entering pose");
        let mut pose = Pose {
            frame: base_frame,
            alpha: 1.0,
            round: 1.0,
            rotation: 0.0,
        };
        apply_scratchpad_pose(&mut pose, sp, 0.0);
        let scale = pose.frame.size.w / base_frame.size.w;
        let dy = (pose.frame.loc.y + pose.frame.size.h * 0.5) - base_center_y;
        min_scale = min_scale.min(scale);
        max_scale = max_scale.max(scale);
        min_center_dy = min_center_dy.min(dy);
        max_rot_deg = max_rot_deg.max(pose.rotation.to_degrees().abs());
    }
    (min_scale, max_scale, min_center_dy, max_rot_deg)
}

fn assert_scratchpad_hide_reaches_zero(
    state: &mut crate::state::State,
    output: &str,
    style: crate::animation::MotionStyle,
) {
    use std::time::{Duration, Instant};

    let hide_start = Instant::now();
    state.hide_scratchpad(true);
    let mut saw_zero = false;
    for ms in (0..=800).step_by(10) {
        let t = hide_start + Duration::from_millis(ms);
        let shown = state.shell.workspaces.scratchpad_shown(output, t);
        if shown.is_none() {
            saw_zero = true;
        } else if saw_zero {
            panic!("{style:?} hide resurfaced after hitting alpha <= 0 at +{ms}ms: {shown:?}");
        }
    }
    assert!(saw_zero, "{style:?} hide must reach hidden state cleanly");
}

#[test]
fn scratchpad_enter_and_exit_differentiate_all_three_presets_and_keep_desktop_at_one() {
    use std::time::{Duration, Instant};

    use crate::{
        animation::MotionStyle,
        geometry::Rectangle,
        render::{OutputElement, output_elements, target::Target},
        scene,
    };

    let base_frame = Rectangle::new((160.0, 120.0).into(), (480.0, 320.0).into());

    for style in MotionStyle::ALL {
        let (mut event_loop, mut state) = headless_state_with(1, (1280, 720), true);
        state.shell.desktop.animations.style = style;
        let output = state.shell.outputs[0].clone();
        let (client, ids) = MappedHarness::spawn(
            &mut state,
            &mut event_loop,
            vec![
                TestWindowSpec {
                    app_id: "org.example.Desktop",
                    ..TestWindowSpec::default()
                },
                TestWindowSpec {
                    app_id: "org.example.Scratch",
                    ..TestWindowSpec::default()
                },
            ],
        );
        let (desktop_id, scratch_id) = (ids[0], ids[1]);
        state.focus(Some(scratch_id));
        state.move_to_scratchpad();
        state
            .shell
            .finish_animations(Instant::now() + Duration::from_secs(5));

        let desktop_rest_size = state
            .shell
            .window(desktop_id)
            .expect("desktop")
            .geometry()
            .size;

        let enter_start = Instant::now();
        state.show_scratchpad(&output);
        let (min_scale, max_scale, min_center_dy, max_rot_deg) =
            sample_scratchpad_enter(&state, enter_start, base_frame);
        let clearance = base_frame.loc.y + base_frame.size.h + 48.0;
        match style {
            MotionStyle::DepthPeel => {
                assert!((min_scale - 0.94).abs() < 0.015 && max_scale <= 1.0005);
                assert!((min_center_dy + clearance + 10.0).abs() < 2.0);
                assert_eq!(max_rot_deg, 0.0);
            }
            MotionStyle::MagneticFan => {
                assert!((min_scale - 0.91).abs() < 0.02 && max_scale > 1.0005);
                assert!((min_center_dy + clearance + 26.0).abs() < 3.0);
                assert!((1.5..=2.0).contains(&max_rot_deg));
            }
            MotionStyle::StackLift => {
                assert!((min_scale - 0.96).abs() < 0.015 && max_scale <= 1.0005);
                assert!((min_center_dy + clearance + 20.0).abs() < 2.5);
                assert_eq!(max_rot_deg, 0.0);
            }
        }

        let mid = enter_start + Duration::from_millis(60);
        let gpu = state.backend.gpu_mut();
        let elements: Vec<OutputElement> = output_elements(
            &mut gpu.renderer,
            &gpu.assets,
            &output,
            &Target::SDR,
            &mut state.shell,
            mid,
            false,
            None,
        )
        .elements;
        let desktop_surf = scene::surface_id(
            state
                .shell
                .window(desktop_id)
                .expect("desktop")
                .wl_surface(),
        );
        let desktop_el = elements
            .iter()
            .find(|el| el.id == desktop_surf)
            .expect("desktop window painted behind scratchpad");
        assert!(desktop_el.rotation.is_none());
        assert_eq!(desktop_el.geometry.size.w, desktop_rest_size.w);
        assert_eq!(desktop_el.geometry.size.h, desktop_rest_size.h);

        let settled = enter_start + Duration::from_secs(3);
        state.shell.workspaces.finish_slides(settled);
        assert!(state.shell.workspaces.scratchpad_pose(settled).is_none());
        assert_scratchpad_hide_reaches_zero(&mut state, &output.name(), style);
        drop(client);
    }
}

#[test]
fn scratchpad_show_and_hide_keep_live_window_opaque_and_clear_top_edge() {
    use std::time::{Duration, Instant};

    use crate::{
        animation::MotionStyle,
        render::{output_elements, target::Target},
        scene,
    };

    for style in MotionStyle::ALL {
        let (mut event_loop, mut state) = headless_state_with(1, (1280, 720), true);
        state.shell.desktop.animations.style = style;
        let output = state.shell.outputs[0].clone();
        let (client, ids) = MappedHarness::spawn(
            &mut state,
            &mut event_loop,
            vec![TestWindowSpec {
                app_id: "org.example.ScratchOpaque",
                ..TestWindowSpec::default()
            }],
        );
        let scratch_id = ids[0];
        state.focus(Some(scratch_id));
        state.move_to_scratchpad();
        state
            .shell
            .finish_animations(Instant::now() + Duration::from_secs(5));

        let enter_start = Instant::now();
        state.show_scratchpad(&output);
        let mid = enter_start + Duration::from_millis(60);
        let gpu = state.backend.gpu_mut();
        let elements = output_elements(
            &mut gpu.renderer,
            &gpu.assets,
            &output,
            &Target::SDR,
            &mut state.shell,
            mid,
            false,
            None,
        )
        .elements;
        let scratch_surf = scene::surface_id(
            state
                .shell
                .window(scratch_id)
                .expect("scratch")
                .wl_surface(),
        );
        let scratch_el = elements
            .iter()
            .find(|el| el.id == scratch_surf)
            .expect("scratchpad window painted mid-enter");
        assert!(
            (scratch_el.alpha - 1.0).abs() < 1e-4,
            "{style:?} scratchpad live window must stay opaque mid-enter (alpha=1.0), got {}",
            scratch_el.alpha
        );

        // At progress == 0.0 (start of enter / end of hide), the opaque window
        // must clear the output top edge completely so it never pops out onscreen.
        let at_zero = {
            let gpu = state.backend.gpu_mut();
            output_elements(
                &mut gpu.renderer,
                &gpu.assets,
                &output,
                &Target::SDR,
                &mut state.shell,
                enter_start,
                false,
                None,
            )
            .elements
        };
        if let Some(el) = at_zero.iter().find(|el| el.id == scratch_surf) {
            let visible_h = el.area().map_or(0, |area| area.size.h);
            assert_eq!(
                visible_h, 0,
                "{style:?} scratchpad window at progress 0 must clear output top edge, visible_h={visible_h}"
            );
        }
        drop(client);
    }
}

#[test]
fn scratchpad_mid_flight_reversal_carries_pose_smoothly_without_pop() {
    use std::time::{Duration, Instant};

    use crate::{
        animation::{MotionStyle, Pose},
        geometry::Rectangle,
        workspaces::apply_scratchpad_pose,
    };

    let (mut event_loop, mut state) = headless_state_with(1, (1280, 720), true);
    state.shell.desktop.animations.style = MotionStyle::MagneticFan;
    let output = state.shell.outputs[0].clone();
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "org.example.Scratch",
            ..TestWindowSpec::default()
        }],
    );
    state.focus(Some(ids[0]));
    state.move_to_scratchpad();
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));

    let base_frame = Rectangle::new((160.0, 120.0).into(), (480.0, 320.0).into());
    let sample_at = |state: &crate::state::State, t: Instant| {
        let sp = state.shell.workspaces.scratchpad_pose(t).expect("pose");
        let mut pose = Pose {
            frame: base_frame,
            alpha: sp.progress.clamp(0.0, 1.0) as f32,
            round: 1.0,
            rotation: 0.0,
        };
        apply_scratchpad_pose(&mut pose, sp, 0.0);
        pose
    };

    // Show, wait 45 ms so progress & bank are mid-flight, then reverse to hide.
    state.show_scratchpad(&output);
    std::thread::sleep(Duration::from_millis(45));
    let before_rev = sample_at(&state, Instant::now());
    assert!(before_rev.alpha > 0.1 && before_rev.rotation.abs() > 1e-3);
    state.hide_scratchpad(true);
    let after_rev = sample_at(&state, Instant::now());
    assert!(
        (before_rev.alpha - after_rev.alpha).abs() < 0.08,
        "mid-enter reversal popped alpha: {} -> {}",
        before_rev.alpha,
        after_rev.alpha
    );
    assert!(
        (before_rev.rotation - after_rev.rotation).abs() < 0.01,
        "mid-enter reversal popped rotation: {} -> {}",
        before_rev.rotation.to_degrees(),
        after_rev.rotation.to_degrees()
    );

    // Reverse back to open mid-hide and verify continuous handoff.
    std::thread::sleep(Duration::from_millis(30));
    let before_reopen = sample_at(&state, Instant::now());
    state.show_scratchpad(&output);
    let after_reopen = sample_at(&state, Instant::now());
    assert!(
        (before_reopen.alpha - after_reopen.alpha).abs() < 0.08,
        "mid-hide reversal popped alpha: {} -> {}",
        before_reopen.alpha,
        after_reopen.alpha
    );
    assert!(
        (before_reopen.rotation - after_reopen.rotation).abs() < 0.01,
        "mid-hide reversal popped rotation: {} -> {}",
        before_reopen.rotation.to_degrees(),
        after_reopen.rotation.to_degrees()
    );
    drop(client);
}

#[test]
fn scratchpad_reduced_motion_fades_in_place_and_disabled_animations_snap() {
    use std::time::{Duration, Instant};

    use crate::{
        animation::{MotionStyle, Pose},
        geometry::Rectangle,
        workspaces::apply_scratchpad_pose,
    };

    let (mut event_loop, mut state) = headless_state_with(1, (1280, 720), true);
    state.shell.desktop.animations.style = MotionStyle::MagneticFan;
    state.shell.desktop.animations.reduced = true;
    let output = state.shell.outputs[0].clone();
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "org.example.Scratch",
            ..TestWindowSpec::default()
        }],
    );
    state.focus(Some(ids[0]));
    state.move_to_scratchpad();
    state
        .shell
        .finish_animations(Instant::now() + Duration::from_secs(3));

    let base_frame = Rectangle::new((160.0, 120.0).into(), (480.0, 320.0).into());
    let start = Instant::now();
    state.show_scratchpad(&output);
    let mid = start + Duration::from_millis(60);
    let sp = state
        .shell
        .workspaces
        .scratchpad_pose(mid)
        .expect("reduced pose");
    assert!(sp.reduced && sp.progress > 0.0 && sp.progress < 1.0);
    let mut pose = Pose {
        frame: base_frame,
        alpha: 1.0,
        round: 1.0,
        rotation: 0.0,
    };
    apply_scratchpad_pose(&mut pose, sp, 0.0);
    assert_eq!(
        pose.frame, base_frame,
        "reduced motion must stay strictly in place"
    );
    assert_eq!(pose.rotation, 0.0, "reduced motion must not rotate");

    // Disabled animations snap instantly on both enter and exit.
    state.shell.desktop.animations.enabled = false;
    state.hide_scratchpad(true);
    let now = Instant::now();
    assert_eq!(
        state.shell.workspaces.scratchpad_shown(&output.name(), now),
        None
    );
    assert!(!state.shell.workspaces.sliding());
    state.show_scratchpad(&output);
    let now = Instant::now();
    assert_eq!(
        state.shell.workspaces.scratchpad_shown(&output.name(), now),
        Some(1.0)
    );
    assert!(state.shell.workspaces.scratchpad_pose(now).is_none());
    assert!(!state.shell.workspaces.sliding());
    drop(client);
}

#[test]
fn move_to_and_from_scratchpad_animates_tuck_hide_and_smooth_pull_out() {
    use std::time::{Duration, Instant};

    use crate::animation::{Kind, MotionStyle};

    for style in MotionStyle::ALL {
        let (mut event_loop, mut state) = headless_state_with(1, (1280, 720), true);
        state.shell.desktop.animations.style = style;
        let output = state.shell.outputs[0].clone();
        let (client, ids) = MappedHarness::spawn(
            &mut state,
            &mut event_loop,
            vec![TestWindowSpec {
                app_id: "org.example.Move",
                ..TestWindowSpec::default()
            }],
        );
        let win_id = ids[0];
        state.focus(Some(win_id));
        state
            .shell
            .finish_animations(Instant::now() + Duration::from_secs(3));
        let pre_frame = state.shell.window(win_id).expect("win").frame().to_f64();

        // Send to hidden scratchpad -> emits Kind::ScratchpadHide closing snapshot.
        state.move_to_scratchpad();
        assert_eq!(
            state.shell.window(win_id).expect("moved").workspace,
            SCRATCHPAD
        );
        assert!(
            state.shell.window(win_id).expect("moved").motion.is_none(),
            "hidden scratchpad window must not retain stale window motion"
        );
        let closing = state
            .shell
            .closing
            .iter()
            .find(|c| c.window == Some(win_id))
            .expect("tuck-away snapshot emitted");
        assert_eq!(closing.motion.kind, Kind::ScratchpadHide);
        let start_pose = closing.motion.pose(Instant::now(), closing.snapshot.pose());
        assert!(
            (start_pose.frame.loc.x - pre_frame.loc.x).abs() < 4.0,
            "{style:?} tuck must start from current window frame"
        );
        let mid_pose = closing.motion.pose(
            Instant::now() + Duration::from_millis(80),
            closing.snapshot.pose(),
        );
        assert!(mid_pose.frame.size.w < pre_frame.size.w);
        assert!(mid_pose.alpha < 1.0);
        if style == MotionStyle::MagneticFan {
            assert!(mid_pose.rotation.abs() > 1e-3);
        } else {
            assert_eq!(mid_pose.rotation, 0.0);
        }

        // Opening scratchpad mid-tuck clears the tuck snapshot cleanly (no ghost duplicate).
        state.show_scratchpad(&output);
        assert!(
            state.shell.closing.iter().all(|c| c.window != Some(win_id)),
            "showing scratchpad must clear in-flight tuck snapshot"
        );

        // Pull window out mid-enter: Kind::ScratchpadPop starts from current visual pose without pop.
        std::thread::sleep(Duration::from_millis(40));
        let now_before = Instant::now();
        let expected_from = {
            let win = state.shell.window(win_id).expect("win");
            let mut pose = win.pose(now_before);
            pose.alpha *= state.shell.workspaces.window_opacity(win, now_before);
            if let Some(sp) = state.shell.workspaces.scratchpad_pose(now_before) {
                crate::workspaces::apply_scratchpad_pose(&mut pose, sp, 0.0);
            }
            pose
        };
        state.move_to_scratchpad();
        let pulled = state.shell.window(win_id).expect("pulled");
        assert_ne!(pulled.workspace, SCRATCHPAD);
        let motion = pulled.motion.expect("pull-out motion attached");
        assert_eq!(motion.kind, Kind::ScratchpadPop);
        let at_start = motion.pose(Instant::now(), pulled.target_pose());
        assert!(
            (at_start.alpha - expected_from.alpha).abs() < 0.12
                && (at_start.frame.loc.y - expected_from.frame.loc.y).abs() < 8.0,
            "{style:?} pull-out jumped from {expected_from:?} to {at_start:?}"
        );
        state
            .shell
            .finish_animations(Instant::now() + Duration::from_secs(3));
        assert!(state.shell.closing.is_empty());
        assert!(
            state
                .shell
                .window(win_id)
                .expect("settled")
                .motion
                .is_none()
        );
        drop(client);
    }
}

fn workspace_send_mid_pose(
    state: &crate::state::State,
    window: crate::window::WindowId,
) -> crate::animation::Pose {
    use std::time::{Duration, Instant};

    use crate::animation::Kind;

    let closing = state
        .shell
        .closing
        .iter()
        .find(|c| c.window == Some(window))
        .expect("workspace send exit snapshot");
    assert_eq!(closing.motion.kind, Kind::WorkspaceSend);
    closing.motion.pose(
        Instant::now() + Duration::from_millis(80),
        closing.snapshot.pose(),
    )
}

#[test]
fn send_to_workspace_without_following_emits_directional_preset_exit_and_clears_on_follow() {
    use std::time::{Duration, Instant};

    use crate::animation::MotionStyle;

    for style in MotionStyle::ALL {
        let (mut event_loop, mut state) = headless_state_with(1, (1280, 720), true);
        state.shell.desktop.animations.style = style;
        let output = state.shell.outputs[0].clone();
        state.shell.workspaces.grow_to(&output.name(), 3);
        let (ws0, ws2) = {
            let ids = state
                .shell
                .workspaces
                .row(&output.name())
                .expect("row")
                .ids();
            (ids[0], ids[2])
        };
        state.switch_workspace(1);
        state
            .shell
            .finish_animations(Instant::now() + Duration::from_secs(3));
        let (client, ids) = MappedHarness::spawn(
            &mut state,
            &mut event_loop,
            vec![
                TestWindowSpec {
                    app_id: "org.example.Right",
                    ..TestWindowSpec::default()
                },
                TestWindowSpec {
                    app_id: "org.example.Left",
                    ..TestWindowSpec::default()
                },
            ],
        );
        let (right_id, left_id) = (ids[0], ids[1]);
        let right_x0 = f64::from(state.shell.window(right_id).expect("r").frame().loc.x);
        let left_x0 = f64::from(state.shell.window(left_id).expect("l").frame().loc.x);

        state.send_to_workspace(right_id, ws2);
        let east_pose = workspace_send_mid_pose(&state, right_id);
        assert!(east_pose.frame.loc.x > right_x0 + 10.0);

        state.send_to_workspace(left_id, ws0);
        let west_pose = workspace_send_mid_pose(&state, left_id);
        assert!(west_pose.frame.loc.x < left_x0 - 10.0);
        if style == MotionStyle::MagneticFan {
            assert!(
                east_pose.rotation.abs() > 1e-3
                    && west_pose.rotation.abs() > 1e-3
                    && east_pose.rotation.signum() != west_pose.rotation.signum(),
                "MagneticFan send left/right must bank in opposite directions"
            );
        } else {
            assert_eq!(east_pose.rotation, 0.0);
            assert_eq!(west_pose.rotation, 0.0);
        }

        state.switch_workspace(2);
        assert!(
            state
                .shell
                .closing
                .iter()
                .all(|c| c.window != Some(right_id))
        );
        assert!(
            state
                .shell
                .closing
                .iter()
                .any(|c| c.window == Some(left_id))
        );

        state.shell.closing.clear();
        state.move_to_workspace(right_id, 1);
        assert!(state.shell.closing.is_empty());
        drop(client);
    }
}

#[test]
fn send_to_workspace_reduced_motion_fades_in_place() {
    use std::time::{Duration, Instant};

    use crate::animation::MotionStyle;

    let (mut event_loop, mut state) = headless_state_with(1, (1280, 720), true);
    state.shell.desktop.animations.style = MotionStyle::MagneticFan;
    state.shell.desktop.animations.reduced = true;
    let output = state.shell.outputs[0].clone();
    state.shell.workspaces.grow_to(&output.name(), 2);
    let ws1 = state
        .shell
        .workspaces
        .row(&output.name())
        .expect("row")
        .ids()[1];
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "org.example.Calm",
            ..TestWindowSpec::default()
        }],
    );
    let orig = state.shell.window(ids[0]).expect("w").frame().to_f64();
    state.send_to_workspace(ids[0], ws1);
    let calm_exit = state
        .shell
        .closing
        .iter()
        .find(|c| c.window == Some(ids[0]))
        .expect("reduced exit snapshot");
    let mid = calm_exit.motion.pose(
        Instant::now() + Duration::from_millis(80),
        calm_exit.snapshot.pose(),
    );
    assert_eq!(
        mid.frame, orig,
        "reduced motion workspace send must fade in place"
    );
    assert_eq!(mid.rotation, 0.0);
    assert!(mid.alpha < 1.0);
    drop(client);
}
