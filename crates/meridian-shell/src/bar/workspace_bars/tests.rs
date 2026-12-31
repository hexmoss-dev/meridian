use std::time::{Duration, Instant};

use meridian_config::groups::Motion;
use meridian_toolkit::{
    Context,
    style::{Choices, Scheme, Style},
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::{motion::*, *};

fn slot(key: &str, active: bool, occupied: bool) -> WorkspaceSlot {
    WorkspaceSlot {
        key: key.to_owned(),
        name: key.to_owned(),
        active,
        occupied,
        urgent: false,
        stream: false,
    }
}

fn four_slots(active: usize) -> Vec<WorkspaceSlot> {
    [
        slot("1", active == 0, true),
        slot("2", active == 1, true),
        slot("3", active == 2, false),
        slot("4", active == 3, false),
    ]
    .into_iter()
    .collect()
}

fn approx(actual: f32, expected: f32, tol: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{label}: expected {expected} +/- {tol}, got {actual}"
    );
}

#[test]
fn resting_slab_geometry_and_opacity_metrics() {
    let slots = four_slots(1);
    let mut output = OutputBars::default();
    let t0 = Instant::now();
    assert!(!output.sync(&slots, MotionPolicy::standard(), t0));

    let frame = compute_frame(&slots, Some(&output), 24.0);
    // Track width: 2 * 3.5 + 4 * 12.0 + 3 * 5.0 = 70.0 px.
    approx(frame.total_width, 70.0, 1e-4, "total width");

    // Resting active slab: 1.18x width, exact SLAB_HEIGHT and y aligned with inactive slabs.
    approx(frame.active.width, 12.0 * 1.18, 1e-4, "active rest width");
    approx(frame.active.height, SLAB_HEIGHT, 1e-4, "active rest height");
    approx(
        frame.active.radius,
        CORNER_RADIUS,
        1e-4,
        "active rest radius",
    );
    approx(
        frame.active.center_x,
        slot_center_x(1, None),
        1e-4,
        "active rest center",
    );

    // Occupied (slot 0) and empty (slots 2, 3) have identical resting size (empScale = 1.00)
    // and exact opacities 40% vs 16%.
    for idx in [0, 2, 3] {
        approx(frame.slabs[idx].width, 12.0, 1e-4, "inactive slab width");
        approx(frame.slabs[idx].height, 4.5, 1e-4, "inactive slab height");
        approx(frame.slabs[idx].radius, 1.8, 1e-4, "inactive slab radius");
        approx(
            frame.active.y,
            frame.slabs[idx].y,
            1e-4,
            "active and inactive share identical vertical baseline",
        );
    }
    approx(frame.slabs[0].alpha, 0.40, 1e-4, "occupied inactive alpha");
    approx(frame.slabs[2].alpha, 0.16, 1e-4, "empty inactive alpha");
    approx(frame.slabs[3].alpha, 0.16, 1e-4, "empty trailing alpha");
    // Base slab directly behind active slab is dimmed by cover fade.
    assert!(
        frame.slabs[1].alpha < 0.04,
        "covered base slab must dim beneath active slab, got {}",
        frame.slabs[1].alpha
    );
}

#[test]
fn analytical_spring_matches_ode_and_preserves_velocity_across_mid_flight_retarget() {
    let t0 = Instant::now();
    let mut output = OutputBars::default();
    let policy = MotionPolicy::standard();

    output.sync(&four_slots(0), policy, t0);
    assert!(output.sync(&four_slots(3), policy, t0));

    // Verify exact analytical 2nd-order spring match at 60 ms.
    let dt1 = Duration::from_millis(60);
    let (changed, moving) = output.advance(policy, t0 + dt1);
    assert!(changed && moving);
    let (expected_away, expected_vel) = ACTIVE_SPRING.after(-3.0, 0.0, 0.06);
    assert!(
        (output.slot_spring.value - (3.0 + expected_away)).abs() < 1e-9,
        "value mismatch: {} vs {}",
        output.slot_spring.value,
        3.0 + expected_away
    );
    assert!(
        (output.slot_spring.velocity - expected_vel).abs() < 1e-9,
        "velocity mismatch: {} vs {}",
        output.slot_spring.velocity,
        expected_vel
    );
    assert!(
        output.slot_spring.velocity > 5.0,
        "mid-flight jump must carry significant positive velocity, got {}",
        output.slot_spring.velocity
    );

    // Mid-flight reversal to slot 0 preserves exact instantaneous value and positive velocity.
    let pos_before = output.slot_spring.value;
    let velocity_before = output.slot_spring.velocity;
    let t_retarget = t0 + dt1 + Duration::from_millis(10);
    let (pre_away, pre_vel) = ACTIVE_SPRING.after(pos_before - 3.0, velocity_before, 0.01);
    assert!(output.sync(&four_slots(0), policy, t_retarget));
    assert!(
        (output.slot_spring.value - (3.0 + pre_away)).abs() < 1e-9,
        "retarget must preserve exact continuous position"
    );
    assert!(
        (output.slot_spring.velocity - pre_vel).abs() < 1e-9,
        "retarget must preserve exact instantaneous velocity"
    );
    assert!(
        output.slot_spring.velocity > 0.0,
        "reversal starts with carried forward momentum before turning back"
    );

    // Shortly after reversal it decelerates smoothly and eventually reaches 0.0.
    let mut now = t_retarget;
    for _ in 0..240 {
        now += TICK_INTERVAL;
        if !output.advance(policy, now).1 {
            break;
        }
    }
    assert!(!output.is_moving());
    assert!((output.slot_spring.value - 0.0).abs() < 1e-9);
    assert!((output.slot_spring.velocity - 0.0).abs() < 1e-9);
}

#[test]
fn velocity_stretch_peaks_mid_flight_and_settles_back_to_resting_metrics() {
    let t0 = Instant::now();
    let policy = MotionPolicy::standard();
    let mut output = OutputBars::default();
    let slots_start = four_slots(0);
    let slots_end = four_slots(3);

    output.sync(&slots_start, policy, t0);
    output.sync(&slots_end, policy, t0);

    let rest_w = SLAB_WIDTH * ACTIVE_SCALE;
    let rest_h = SLAB_HEIGHT;
    let rest_r = CORNER_RADIUS;

    let mut max_w = rest_w;
    let mut min_h = rest_h;
    let mut saw_trailing_bias = false;
    let mut now = t0;
    let mut frames = 0usize;

    while frames < 300 {
        now += TICK_INTERVAL;
        frames += 1;
        let (_, moving) = output.advance(policy, now);
        let frame = compute_frame(&slots_end, Some(&output), 24.0);
        if frame.active.width > max_w {
            max_w = frame.active.width;
        }
        if frame.active.height < min_h {
            min_h = frame.active.height;
        }
        let raw_pos = center_x_at(output.slot_spring.value as f32, slots_end.len(), None);
        if output.slot_spring.velocity > 1.0 && frame.active.center_x < raw_pos - 0.1 {
            saw_trailing_bias = true;
        }
        if !moving {
            break;
        }
    }

    assert!(
        max_w > rest_w + 4.0,
        "3-slot jump must visibly stretch active slab horizontally: peak={max_w}, rest={rest_w}"
    );
    assert!(
        min_h < rest_h - 0.5,
        "velocity stretch must subtly pinch height mid-flight: min_h={min_h}, rest_h={rest_h}"
    );
    assert!(
        saw_trailing_bias,
        "active slab center must trail slightly behind velocity vector mid-flight"
    );
    assert!(!output.is_moving(), "spring must settle well within 2.5 s");

    let settled = compute_frame(&slots_end, Some(&output), 24.0);
    approx(settled.active.width, rest_w, 1e-4, "settled active width");
    approx(settled.active.height, rest_h, 1e-4, "settled active height");
    approx(settled.active.radius, rest_r, 1e-4, "settled active radius");
    approx(
        settled.active.center_x,
        slot_center_x(3, None),
        1e-4,
        "settled active center",
    );
}

#[test]
fn zero_motion_settle_stops_ticking_and_idle_gap_does_not_snap_next_jump() {
    let t0 = Instant::now();
    let policy = MotionPolicy::standard();
    let mut output = OutputBars::default();

    output.sync(&four_slots(0), policy, t0);
    assert!(!output.is_moving());
    assert_eq!(output.advance(policy, t0 + TICK_INTERVAL), (false, false));

    // Jump 0 -> 1 and advance until settled.
    assert!(output.sync(&four_slots(1), policy, t0));
    let mut now = t0;
    let mut steps = 0usize;
    while output.is_moving() && steps < 300 {
        now += TICK_INTERVAL;
        steps += 1;
        output.advance(policy, now);
    }
    assert!(!output.is_moving(), "must settle within 300 frames");
    // Once settled, subsequent ticks do nothing and request no further ticks.
    assert_eq!(output.advance(policy, now + TICK_INTERVAL), (false, false));

    // Sit idle for 10 minutes, then jump 1 -> 3: must start gliding smoothly,
    // not swallow 600 s of idle elapsed time.
    let later = now + Duration::from_secs(600);
    assert!(output.sync(&four_slots(3), policy, later));
    let (changed, moving) = output.advance(policy, later + TICK_INTERVAL);
    assert!(changed && moving);
    assert!(
        output.slot_spring.value > 1.0 && output.slot_spring.value < 1.25,
        "first frame after long idle must glide smoothly from 1.0, got {}",
        output.slot_spring.value
    );
}

#[test]
fn reduced_motion_and_animations_off_snap_directly_with_zero_stretch_or_ticks() {
    let animations_off = MotionPolicy::from_motion(&Motion {
        animations: false,
        reduced_motion: false,
        ..Motion::default()
    });
    let reduced_motion = MotionPolicy::from_motion(&Motion {
        animations: true,
        reduced_motion: true,
        ..Motion::default()
    });
    assert!(!animations_off.animate);
    assert!(!reduced_motion.animate);

    for policy in [animations_off, reduced_motion] {
        let t0 = Instant::now();
        let mut output = OutputBars::default();
        output.sync(&four_slots(0), policy, t0);
        assert!(!output.sync(&four_slots(3), policy, t0 + TICK_INTERVAL));
        assert!(!output.is_moving());
        assert!((output.slot_spring.value - 3.0).abs() < 1e-9);
        assert!((output.slot_spring.velocity - 0.0).abs() < 1e-9);

        let frame = compute_frame(&four_slots(3), Some(&output), 24.0);
        approx(
            frame.active.width,
            SLAB_WIDTH * ACTIVE_SCALE,
            1e-4,
            "snapped width",
        );
        approx(frame.active.height, SLAB_HEIGHT, 1e-4, "snapped height");
        approx(
            frame.active.center_x,
            slot_center_x(3, None),
            1e-4,
            "snapped center",
        );

        // Hover feedback snaps instantaneously without scheduling ticks.
        assert!(output.set_hover("1", true, policy, t0 + TICK_INTERVAL * 2));
        assert!(!output.is_moving());
        let hovered_frame = compute_frame(&four_slots(3), Some(&output), 24.0);
        approx(
            hovered_frame.slabs[0].alpha,
            OCCUPIED_OPACITY + HOVER_OPACITY_BOOST,
            1e-4,
            "instant hover opacity",
        );
    }

    // Disabling animations mid-flight snaps all running springs immediately.
    let t0 = Instant::now();
    let mut bars = WorkspaceBars::default();
    bars.sync_output("DP-1", &four_slots(0), MotionPolicy::standard(), t0);
    bars.sync_output("DP-1", &four_slots(3), MotionPolicy::standard(), t0);
    bars.advance_all(MotionPolicy::standard(), t0 + Duration::from_millis(40));
    assert!(bars.any_moving());
    assert!(bars.sync_motion(MotionPolicy::instant()));
    assert!(!bars.any_moving());
    let dp1 = bars.get("DP-1").expect("DP-1 state");
    assert!((dp1.slot_spring.value - 3.0).abs() < 1e-9);
    assert!((dp1.slot_spring.velocity - 0.0).abs() < 1e-9);
}

#[test]
fn multi_output_state_is_isolated_and_disconnected_outputs_are_pruned() {
    let t0 = Instant::now();
    let policy = MotionPolicy::standard();
    let mut bars = WorkspaceBars::default();

    bars.sync_output("DP-1", &four_slots(0), policy, t0);
    bars.sync_output("HDMI-A-1", &four_slots(2), policy, t0);
    assert!(!bars.any_moving());

    // Switch only DP-1 to workspace 3.
    assert!(bars.sync_output("DP-1", &four_slots(3), policy, t0));
    assert!(bars.any_moving());
    assert!(bars.get("DP-1").expect("DP-1").is_moving());
    assert!(!bars.get("HDMI-A-1").expect("HDMI-A-1").is_moving());

    bars.advance_all(policy, t0 + Duration::from_millis(50));
    assert!(bars.get("DP-1").expect("DP-1").slot_spring.value > 0.1);
    assert!((bars.get("HDMI-A-1").expect("HDMI-A-1").slot_spring.value - 2.0).abs() < 1e-9);

    // Pruning DP-1 removes its active spring so any_moving drops to false.
    bars.retain_outputs(&["HDMI-A-1"]);
    assert!(bars.get("DP-1").is_none());
    assert!(bars.get("HDMI-A-1").is_some());
    assert!(!bars.any_moving());
}

#[test]
fn workspace_add_remove_clamps_bounds_and_shifts_unchanged_active_slot() {
    let t0 = Instant::now();
    let policy = MotionPolicy::standard();
    let mut output = OutputBars::default();

    // Start on last workspace (index 3 of 4).
    output.sync(&four_slots(3), policy, t0);
    assert!((output.slot_spring.value - 3.0).abs() < 1e-9);

    // Workspace 4 removed and workspace 3 becomes active (index 2 of 3):
    // spring clamps cleanly inside 0..=2 with zero out-of-bounds travel.
    let shrunk = vec![
        slot("1", false, true),
        slot("2", false, true),
        slot("3", true, false),
    ];
    output.sync(&shrunk, policy, t0 + TICK_INTERVAL);
    assert!(output.slot_spring.value <= 2.0);
    assert!((output.slot_spring.value - 2.0).abs() < 1e-9);
    assert!(!output.is_moving());

    // Remove earlier workspace "1" while active workspace "3" stays active (index 2 -> 1):
    // active slab shifts with its workspace without triggering a spurious glide.
    let shifted = vec![slot("2", false, true), slot("3", true, false)];
    assert!(!output.sync(&shifted, policy, t0 + TICK_INTERVAL * 2));
    assert!((output.slot_spring.value - 1.0).abs() < 1e-9);
    assert!(!output.is_moving());

    // Empty workspace list resets cleanly.
    assert!(!output.sync(&[], policy, t0 + TICK_INTERVAL * 3));
    assert!(!output.initialized);
    assert!(!output.is_moving());
}

#[test]
fn stream_workspace_adds_separator_gap_continuous_hits_and_accent_fill() {
    let slots = vec![
        slot("1", false, true),
        slot("2", false, false),
        WorkspaceSlot {
            key: "stream-1".to_owned(),
            name: "Workstation".to_owned(),
            active: true,
            occupied: true,
            urgent: false,
            stream: true,
        },
    ];
    let first_stream = first_stream_index(&slots);
    assert_eq!(first_stream, Some(2));

    let ordinary_gap = slot_center_x(1, first_stream) - slot_center_x(0, first_stream);
    let stream_step = slot_center_x(2, first_stream) - slot_center_x(1, first_stream);
    approx(ordinary_gap, PITCH, 1e-4, "ordinary pitch");
    approx(stream_step, PITCH + dots::STREAM_GAP, 1e-4, "stream pitch");

    // Midpoint interpolation across stream gap lands halfway between slot 1 and slot 2.
    approx(
        center_x_at(1.5, slots.len(), first_stream),
        f32::midpoint(
            slot_center_x(1, first_stream),
            slot_center_x(2, first_stream),
        ),
        1e-4,
        "interpolated center across stream gap",
    );

    // Hit spans tile 0..total_width seamlessly with no gaps or overlaps.
    let total = total_width(slots.len(), first_stream);
    let mut cursor = 0.0;
    for index in 0..slots.len() {
        let (left, width) = hit_span(index, slots.len(), first_stream);
        approx(left, cursor, 1e-4, "contiguous hit span start");
        assert!(width > 0.0);
        cursor = left + width;
    }
    approx(cursor, total, 1e-4, "hit spans cover full track width");

    let frame = compute_frame(&slots, None, 24.0);
    assert!(frame.active.stream);
    assert!(frame.slabs[2].stream);
}

#[derive(Clone, Debug, PartialEq)]
enum HarnessMsg {
    Activate(String),
    Hover(String, bool),
    ContainerHover(bool),
    Rested(String),
    Scroll(f32),
    ScrollEnd,
    Overview,
}

struct BarsHarness {
    slots: Vec<WorkspaceSlot>,
    state: OutputBars,
    events: Vec<HarnessMsg>,
    choices: Choices,
}

impl BarsHarness {
    fn new(slots: Vec<WorkspaceSlot>, choices: Choices) -> Self {
        let mut state = OutputBars::default();
        state.sync(&slots, MotionPolicy::instant(), Instant::now());
        Self {
            slots,
            state,
            events: Vec::new(),
            choices,
        }
    }
}

impl Component for BarsHarness {
    type Message = HarnessMsg;

    fn choices(&self, _session: Choices) -> Choices {
        self.choices
    }

    fn update(&mut self, msg: HarnessMsg) {
        let now = Instant::now();
        match &msg {
            HarnessMsg::Hover(key, inside) => {
                self.state
                    .set_hover(key, *inside, MotionPolicy::instant(), now);
            }
            HarnessMsg::ContainerHover(false) => {
                self.state.clear_hover(MotionPolicy::instant(), now);
            }
            HarnessMsg::Activate(_)
            | HarnessMsg::ContainerHover(true)
            | HarnessMsg::Rested(_)
            | HarnessMsg::Scroll(_)
            | HarnessMsg::ScrollEnd
            | HarnessMsg::Overview => {}
        }
        self.events.push(msg);
    }

    fn view(&self, _: &Context) -> Vec<Surface<HarnessMsg>> {
        let accent = meridian_toolkit::paint::ACCENT_TEXT;
        let bars = view(
            &self.slots,
            Some(&self.state),
            24.0,
            accent,
            Callbacks {
                activate: Box::new(|id| HarnessMsg::Activate(id.to_owned())),
                hover: Box::new(|id, inside| HarnessMsg::Hover(id.to_owned(), inside)),
                rested: Box::new(|id| HarnessMsg::Rested(id.to_owned())),
                container_hover: Box::new(HarnessMsg::ContainerHover),
                scroll: Box::new(|delta| HarnessMsg::Scroll(delta.dy)),
                scroll_end: HarnessMsg::ScrollEnd,
                overview: HarnessMsg::Overview,
            },
        );
        vec![window("workspace-bars-harness", WindowOptions::new(), bars)]
    }
}

#[test]
fn driver_renders_exact_slab_metrics_opacities_and_urgent_accent() {
    let mut slots = four_slots(0);
    slots[2].urgent = true;
    let choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let style = Style::new(choices);
    let driver = Driver::with_size(140.0, 32.0, move |_| BarsHarness::new(slots, choices));

    // Active slab renders 1.18x width with SLAB_HEIGHT and exact vertical alignment.
    let active_rect = driver
        .drawn_background_of_key("workspace-bars-active")
        .expect("active slab drawn");
    approx(
        active_rect.rect.width,
        SLAB_WIDTH * ACTIVE_SCALE,
        1e-2,
        "drawn active w",
    );
    approx(active_rect.rect.height, SLAB_HEIGHT, 1e-2, "drawn active h");
    approx(active_rect.radii[0], CORNER_RADIUS, 1e-2, "drawn active r");
    approx(active_rect.color[3], 1.0, 1e-3, "active opacity 100%");

    // Occupied inactive slab (slot 1): 40% foreground alpha.
    let occ_rect = driver
        .drawn_background_of_key(("bar-slab", "2".to_owned()))
        .expect("occupied slab drawn");
    approx(occ_rect.rect.width, SLAB_WIDTH, 1e-2, "occupied w");
    approx(occ_rect.rect.height, SLAB_HEIGHT, 1e-2, "occupied h");
    approx(occ_rect.radii[0], CORNER_RADIUS, 1e-2, "occupied r");
    approx(
        active_rect.rect.y,
        occ_rect.rect.y,
        1e-3,
        "active and occupied slabs share identical y",
    );
    approx(
        occ_rect.color[3],
        OCCUPIED_OPACITY,
        1e-3,
        "occupied alpha 40%",
    );

    // Empty inactive slab (slot 3): 16% foreground alpha, identical dimensions.
    let empty_rect = driver
        .drawn_background_of_key(("bar-slab", "4".to_owned()))
        .expect("empty slab drawn");
    approx(empty_rect.rect.width, SLAB_WIDTH, 1e-2, "empty w");
    approx(empty_rect.rect.height, SLAB_HEIGHT, 1e-2, "empty h");
    approx(empty_rect.color[3], EMPTY_OPACITY, 1e-3, "empty alpha 16%");

    // Urgent inactive slab (slot 2): rendered in semantic accent color.
    let urgent_rect = driver
        .drawn_background_of_key(("bar-slab", "3".to_owned()))
        .expect("urgent slab drawn");
    let expected_accent = style.glass_accent().color;
    approx(
        urgent_rect.color[0],
        expected_accent[0],
        1e-2,
        "urgent accent R",
    );
    approx(
        urgent_rect.color[1],
        expected_accent[1],
        1e-2,
        "urgent accent G",
    );
    approx(
        urgent_rect.color[2],
        expected_accent[2],
        1e-2,
        "urgent accent B",
    );
}

#[test]
fn driver_handles_click_gap_click_hover_and_middle_click() {
    let slots = four_slots(0);
    let choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let mut driver = Driver::with_size(140.0, 32.0, move |_| BarsHarness::new(slots, choices));

    // Clicking slab 2 by accessible name emits Activate("2").
    driver.press("Workspace 2");
    assert!(
        driver.with(|h| h.events.contains(&HarnessMsg::Activate("2".to_owned()))),
        "clicking Workspace 2 must emit Activate(\"2\")"
    );

    // Clicking inside the gap closer to slab 3 still hits slab 3 (zero dead gap).
    let x_offset = BUTTON_MARGIN.left + BAR_SIDES;
    let slab1_x = x_offset + slot_center_x(0, None);
    let slab2_x = x_offset + slot_center_x(1, None);
    let slab3_gap_x = x_offset + slot_center_x(2, None) - SLAB_WIDTH / 2.0 - 1.0;
    driver.click_at(slab3_gap_x, 16.0);
    assert!(
        driver.with(|h| h.events.contains(&HarnessMsg::Activate("3".to_owned()))),
        "clicking gap edge adjacent to Workspace 3 must activate Workspace 3"
    );

    // Hovering active slab 1 does not lift it or inflate its inactive base slab.
    driver.pointer_move(slab1_x, 16.0);
    let active_after_hover = driver
        .drawn_background_of_key("workspace-bars-active")
        .expect("active slab after hover");
    approx(
        active_after_hover.rect.width,
        SLAB_WIDTH * ACTIVE_SCALE,
        1e-2,
        "hovering active slab does not alter active width",
    );

    // Hovering inactive slab 2 boosts its opacity and width without shifting height.
    driver.pointer_move(slab2_x, 16.0);
    let hovered_rect = driver
        .drawn_background_of_key(("bar-slab", "2".to_owned()))
        .expect("hovered slab drawn");
    approx(
        hovered_rect.color[3],
        OCCUPIED_OPACITY + HOVER_OPACITY_BOOST,
        1e-2,
        "hovered occupied alpha",
    );
    assert!(hovered_rect.rect.width > SLAB_WIDTH + 0.3);
    approx(
        hovered_rect.rect.height,
        SLAB_HEIGHT,
        1e-3,
        "hovering inactive slab keeps resting height",
    );
    approx(
        hovered_rect.radii[0],
        CORNER_RADIUS,
        1e-3,
        "hovering inactive slab keeps resting corner radius",
    );
    approx(
        hovered_rect.rect.y,
        active_after_hover.rect.y,
        1e-3,
        "hovering inactive slab does not shift vertical alignment",
    );

    // Middle-click anywhere over the bars emits Overview.
    driver.middle_click_at(slab2_x, 16.0);
    assert!(
        driver.with(|h| h.events.contains(&HarnessMsg::Overview)),
        "middle-click on workspace-bars must emit Overview"
    );

    // Leaving the widget clears hover back to resting 40% opacity.
    driver.pointer_leave();
    let after_leave = driver
        .drawn_background_of_key(("bar-slab", "2".to_owned()))
        .expect("slab after leave");
    approx(
        after_leave.color[3],
        OCCUPIED_OPACITY,
        1e-2,
        "hover cleared on leave",
    );
}

#[test]
fn driver_adapts_ink_to_light_and_dark_schemes_and_activates_stream_slot() {
    let stream_slots = vec![
        slot("1", false, true),
        slot("2", false, false),
        WorkspaceSlot {
            key: "stream-1".to_owned(),
            name: "Workstation".to_owned(),
            active: true,
            occupied: true,
            urgent: false,
            stream: true,
        },
    ];
    let light_choices = Choices {
        scheme: Scheme::Light,
        glass: false,
        ..Choices::default()
    };
    let light_style = Style::new(light_choices);
    let mut light_driver = Driver::with_size(140.0, 32.0, move |_| {
        BarsHarness::new(stream_slots, light_choices)
    });

    // Occupied slab inherits dark ink on light scheme at 40% alpha.
    let light_occ = light_driver
        .drawn_background_of_key(("bar-slab", "1".to_owned()))
        .expect("light occupied slab");
    assert!(
        light_occ.color[0] < 0.35,
        "light scheme foreground ink must be dark, got {:?}",
        light_occ.color
    );
    approx(
        light_occ.color[3],
        OCCUPIED_OPACITY,
        1e-3,
        "light occupied alpha",
    );

    // Active stream slab uses accent color instead of plain foreground.
    let stream_active = light_driver
        .drawn_background_of_key("workspace-bars-active")
        .expect("active stream slab");
    let expected = light_style.accent.color;
    approx(
        stream_active.color[0],
        expected[0],
        1e-2,
        "stream active accent R",
    );
    approx(
        stream_active.color[1],
        expected[1],
        1e-2,
        "stream active accent G",
    );
    approx(
        stream_active.color[2],
        expected[2],
        1e-2,
        "stream active accent B",
    );

    // Stream workspace exposes its streamed accessible name and activates on press.
    light_driver.press("Workspace Workstation, streamed");
    assert!(
        light_driver.with(|h| h
            .events
            .contains(&HarnessMsg::Activate("stream-1".to_owned()))),
        "pressing streamed workspace must emit Activate(\"stream-1\")"
    );
}

#[test]
fn workspace_bars_stays_on_bar_during_overflow_alongside_dots_and_switcher() {
    assert!(super::super::applets::KEPT.contains(&"workspace-bars"));
    assert!(super::super::applets::KEPT.contains(&"workspace-dots"));
    assert!(super::super::applets::KEPT.contains(&"workspaces"));
}
