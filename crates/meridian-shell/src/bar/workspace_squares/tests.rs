use std::time::{Duration, Instant};

use meridian_config::groups::Motion;
use meridian_toolkit::{
    Context,
    style::{Choices, Scheme, Style},
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;
use crate::bar::{
    applets::BUTTON_MARGIN,
    workspace_bars::{
        BAR_SIDES,
        motion::{MotionPolicy, TICK_INTERVAL, WorkspaceSlot},
    },
};

fn ws(key: &str, active: bool, occupied: bool) -> WorkspaceSlot {
    WorkspaceSlot {
        key: key.to_owned(),
        name: key.to_owned(),
        active,
        occupied,
        urgent: false,
        stream: false,
    }
}

fn sample_slots(active: usize) -> Vec<WorkspaceSlot> {
    [
        ws("1", active == 0, true),
        ws("2", active == 1, true),
        ws("3", active == 2, false),
        ws("4", active == 3, false),
    ]
    .into_iter()
    .collect()
}

fn assert_near(actual: f32, expected: f32, tol: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{label}: expected {expected} +/- {tol}, got {actual}"
    );
}

#[test]
fn resting_geometry_gaps_and_opacities_match_spec() {
    let slots = sample_slots(0);
    let mut state = OutputSquares::default();
    let t0 = Instant::now();
    assert!(!state.sync(&slots, MotionPolicy::standard(), t0));

    let frame = compute_frame(&slots, Some(&state), 24.0);
    let empty_side = SQUARE_SIZE * EMPTY_SCALE;
    let expected_total =
        TRACK_PAD * 2.0 + ACTIVE_WIDTH + SQUARE_SIZE + empty_side * 2.0 + GAP * 3.0;
    assert_near(frame.total_width, expected_total, 1e-4, "total width");

    // Active occupied workspace expands 3:1 to 18x6 at 100% ink.
    let active_sq = frame.squares[0];
    assert_near(active_sq.width, 18.0, 1e-4, "active width");
    assert_near(active_sq.height, 6.0, 1e-4, "active height");
    assert_near(active_sq.radius, 2.0, 1e-4, "active radius");
    assert_near(active_sq.alpha, 1.0, 1e-4, "active alpha");

    // Occupied inactive square: 6x6 at 44% ink, sharing baseline with active bar.
    let occ_sq = frame.squares[1];
    assert_near(occ_sq.width, 6.0, 1e-4, "occupied width");
    assert_near(occ_sq.height, 6.0, 1e-4, "occupied height");
    assert_near(occ_sq.radius, 2.0, 1e-4, "occupied radius");
    assert_near(occ_sq.alpha, 0.44, 1e-4, "occupied alpha");
    assert_near(occ_sq.y, active_sq.y, 1e-4, "active & occupied baseline");

    // Empty inactive squares: 5.04x5.04 at 20% ink, vertically centered.
    for index in [2, 3] {
        let empty_sq = frame.squares[index];
        assert_near(empty_sq.width, 5.04, 1e-4, "empty width");
        assert_near(empty_sq.height, 5.04, 1e-4, "empty height");
        assert_near(empty_sq.radius, 2.0, 1e-4, "empty radius");
        assert_near(empty_sq.alpha, 0.20, 1e-4, "empty alpha");
        assert_near(
            empty_sq.y + empty_sq.height / 2.0,
            12.0,
            1e-4,
            "empty vertically centered",
        );
    }

    // Every pair of adjacent squares maintains an exact 5.5 px edge-to-edge gap.
    for pair in frame.squares.windows(2) {
        let gap = pair[1].x - (pair[0].x + pair[0].width);
        assert_near(gap, 5.5, 1e-4, "edge-to-edge gap");
    }

    // Active empty workspace still expands to full 18x6 at 100% ink.
    let empty_active = sample_slots(2);
    let empty_frame = compute_frame(&empty_active, None, 24.0);
    assert_near(empty_frame.squares[2].width, 18.0, 1e-4, "active empty w");
    assert_near(empty_frame.squares[2].height, 6.0, 1e-4, "active empty h");
    assert_near(
        empty_frame.squares[2].alpha,
        1.0,
        1e-4,
        "active empty alpha",
    );
}

#[test]
fn hover_lifts_inactive_opacity_and_clamps_without_altering_active() {
    let t0 = Instant::now();
    let instant = MotionPolicy::instant();
    let mut state = OutputSquares::default();
    let mut slots = sample_slots(0);
    slots[3].urgent = true;
    state.sync(&slots, instant, t0);

    // Hovering occupied inactive lifts 0.44 -> 0.60.
    assert!(state.set_hover("2", true, instant, t0));
    let occ_hover = compute_frame(&slots, Some(&state), 24.0);
    assert_near(occ_hover.squares[1].alpha, 0.60, 1e-4, "hovered occupied");
    assert_near(occ_hover.squares[1].width, 6.0, 1e-4, "hovered occupied w");

    // Hovering empty inactive lifts 0.20 -> 0.36.
    assert!(state.set_hover("3", true, instant, t0));
    let empty_hover = compute_frame(&slots, Some(&state), 24.0);
    assert_near(empty_hover.squares[2].alpha, 0.36, 1e-4, "hovered empty");
    assert_near(empty_hover.squares[1].alpha, 0.44, 1e-4, "previous cleared");

    // Hovering urgent inactive clamps alpha cleanly to 1.0.
    assert!(state.set_hover("4", true, instant, t0));
    let urgent_hover = compute_frame(&slots, Some(&state), 24.0);
    assert!(urgent_hover.squares[3].alpha <= 1.0);
    assert_near(urgent_hover.squares[3].alpha, 1.0, 1e-4, "urgent clamped");

    // Hovering active bar does not lift or trigger movement.
    assert!(state.set_hover("1", true, instant, t0));
    assert!(!state.is_moving());
    let active_hover = compute_frame(&slots, Some(&state), 24.0);
    assert_near(active_hover.squares[0].alpha, 1.0, 1e-4, "active stays 1.0");

    // Switching away while pointer remains on slot 1 applies hover to now-inactive slot 1.
    let switched = sample_slots(1);
    state.sync(&switched, instant, t0);
    let after_switch = compute_frame(&switched, Some(&state), 24.0);
    assert_near(
        after_switch.squares[0].alpha,
        OCCUPIED_OPACITY + HOVER_OPACITY_BOOST,
        1e-4,
        "newly inactive hovered slot receives +16% lift",
    );
}

#[test]
fn analytical_spring_drives_active_and_occupied_weights_and_keeps_width_invariant() {
    let t0 = Instant::now();
    let policy = MotionPolicy::standard();
    let mut state = OutputSquares::default();

    // Start on slot 0 (occupied), slot 1 (occupied), slot 2 (empty).
    let start_slots = sample_slots(0);
    state.sync(&start_slots, policy, t0);
    let initial_width = compute_frame(&start_slots, Some(&state), 24.0).total_width;

    // Activate slot 1 and mark slot 2 newly occupied at the same time.
    let mut next_slots = sample_slots(1);
    next_slots[2].occupied = true;
    assert!(state.sync(&next_slots, policy, t0));

    // Verify exact analytical 2nd-order ODE response at 60 ms for active & occupied springs.
    let dt = Duration::from_millis(60);
    let (changed, moving) = state.advance(policy, t0 + dt);
    assert!(changed && moving);

    let (away_grow, vel_grow) = ACTIVE_SPRING.after(-1.0, 0.0, 0.06);
    let (away_shrink, vel_shrink) = ACTIVE_SPRING.after(1.0, 0.0, 0.06);
    assert!((state.slots[0].act.value - away_shrink).abs() < 1e-9);
    assert!((state.slots[0].act.velocity - vel_shrink).abs() < 1e-9);
    assert!((state.slots[1].act.value - (1.0 + away_grow)).abs() < 1e-9);
    assert!((state.slots[1].act.velocity - vel_grow).abs() < 1e-9);
    assert!((state.slots[2].occ.value - (1.0 + away_grow)).abs() < 1e-9);
    assert!((state.slots[2].occ.velocity - vel_grow).abs() < 1e-9);

    // Mid-flight retarget back to slot 0 preserves continuous velocity without resetting.
    let prev_act0 = state.slots[0].act.value;
    let prev_vel0 = state.slots[0].act.velocity;
    let t_retarget = t0 + dt + Duration::from_millis(12);
    let (expected_away, expected_vel) = ACTIVE_SPRING.after(prev_act0, prev_vel0, 0.012);
    assert!(state.sync(&start_slots, policy, t_retarget));
    assert!((state.slots[0].act.value - expected_away).abs() < 1e-9);
    assert!((state.slots[0].act.velocity - expected_vel).abs() < 1e-9);

    // Occupied-to-occupied switch keeps total track width invariant at every frame.
    let mut invariant = OutputSquares::default();
    let occ_start = sample_slots(0);
    let occ_end = sample_slots(1);
    invariant.sync(&occ_start, policy, t0);
    invariant.sync(&occ_end, policy, t0);
    let mut now = t0;
    for _ in 0..120 {
        now += TICK_INTERVAL;
        let (_, still) = invariant.advance(policy, now);
        let frame = compute_frame(&occ_end, Some(&invariant), 24.0);
        assert_near(
            frame.total_width,
            initial_width,
            1e-3,
            "occupied-to-occupied width stays constant",
        );
        if !still {
            break;
        }
    }
    assert!(!invariant.is_moving());
}

#[test]
fn spring_settles_with_zero_idle_wakeups_and_handles_long_idle_gap() {
    let t0 = Instant::now();
    let policy = MotionPolicy::standard();
    let mut outputs = WorkspaceSquares::default();

    outputs.sync_output("DP-1", &sample_slots(0), policy, t0);
    assert!(!outputs.any_moving());
    assert_eq!(
        outputs.advance_all(policy, t0 + TICK_INTERVAL),
        (false, false)
    );

    assert!(outputs.sync_output("DP-1", &sample_slots(2), policy, t0));
    assert!(outputs.any_moving());

    let mut now = t0;
    let mut ticks = 0usize;
    while outputs.any_moving() && ticks < 240 {
        now += TICK_INTERVAL;
        ticks += 1;
        outputs.advance_all(policy, now);
    }
    assert!(!outputs.any_moving(), "must settle well within 2 seconds");
    assert_eq!(
        outputs.advance_all(policy, now + TICK_INTERVAL),
        (false, false),
        "settled springs must produce zero idle wakeups"
    );

    // After 10 minutes idle, switching workspaces starts smoothly rather than snapping.
    let later = now + Duration::from_secs(600);
    assert!(outputs.sync_output("DP-1", &sample_slots(0), policy, later));
    let (changed, moving) = outputs.advance_all(policy, later + TICK_INTERVAL);
    assert!(changed && moving);
    let act0 = outputs.get("DP-1").expect("DP-1").slots[0].act.value;
    assert!(
        act0 > 0.0 && act0 < 0.25,
        "first tick after long idle must animate smoothly, got {act0}"
    );
}

#[test]
fn reduced_motion_and_disabled_animations_snap_instantly_with_zero_ticks() {
    let off = MotionPolicy::from_motion(&Motion {
        animations: false,
        reduced_motion: false,
        ..Motion::default()
    });
    let reduced = MotionPolicy::from_motion(&Motion {
        animations: true,
        reduced_motion: true,
        ..Motion::default()
    });
    assert!(!off.animate && !reduced.animate);

    for policy in [off, reduced] {
        let t0 = Instant::now();
        let mut state = OutputSquares::default();
        state.sync(&sample_slots(0), policy, t0);
        assert!(!state.sync(&sample_slots(3), policy, t0 + TICK_INTERVAL));
        assert!(!state.is_moving());
        let frame = compute_frame(&sample_slots(3), Some(&state), 24.0);
        assert_near(frame.squares[3].width, ACTIVE_WIDTH, 1e-4, "snapped active");
        assert_near(frame.squares[0].width, SQUARE_SIZE, 1e-4, "snapped prev");

        assert!(state.set_hover("1", true, policy, t0 + TICK_INTERVAL * 2));
        assert!(!state.is_moving());
        let hovered = compute_frame(&sample_slots(3), Some(&state), 24.0);
        assert_near(
            hovered.squares[0].alpha,
            OCCUPIED_OPACITY + HOVER_OPACITY_BOOST,
            1e-4,
            "instant hover lift",
        );
    }

    // Turning animations off mid-flight snaps every spring immediately.
    let t0 = Instant::now();
    let mut outputs = WorkspaceSquares::default();
    outputs.sync_output("DP-1", &sample_slots(0), MotionPolicy::standard(), t0);
    outputs.sync_output("DP-1", &sample_slots(2), MotionPolicy::standard(), t0);
    outputs.advance_all(MotionPolicy::standard(), t0 + Duration::from_millis(40));
    assert!(outputs.any_moving());
    assert!(outputs.sync_motion(MotionPolicy::instant()));
    assert!(!outputs.any_moving());
    let dp1 = outputs.get("DP-1").expect("DP-1");
    assert!((dp1.slots[2].act.value - 1.0).abs() < 1e-9);
    assert!((dp1.slots[2].act.velocity - 0.0).abs() < 1e-9);
}

#[test]
fn multi_output_state_is_isolated_and_dynamic_slot_changes_reconcile() {
    let t0 = Instant::now();
    let policy = MotionPolicy::standard();
    let mut outputs = WorkspaceSquares::default();

    outputs.sync_output("DP-1", &sample_slots(0), policy, t0);
    outputs.sync_output("HDMI-A-1", &sample_slots(1), policy, t0);
    assert!(!outputs.any_moving());

    assert!(outputs.sync_output("DP-1", &sample_slots(3), policy, t0));
    assert!(outputs.get("DP-1").expect("DP-1").is_moving());
    assert!(!outputs.get("HDMI-A-1").expect("HDMI-A-1").is_moving());

    outputs.retain_outputs(&["HDMI-A-1"]);
    assert!(outputs.get("DP-1").is_none());
    assert!(!outputs.any_moving());

    // Removing hovered workspace prunes hover cleanly; empty list resets initialized.
    let mut state = OutputSquares::default();
    state.sync(&sample_slots(0), MotionPolicy::instant(), t0);
    state.set_hover("4", true, MotionPolicy::instant(), t0);
    assert_eq!(state.hovered_key.as_deref(), Some("4"));
    let shrunk = vec![ws("1", true, true), ws("2", false, true)];
    state.sync(&shrunk, MotionPolicy::instant(), t0 + TICK_INTERVAL);
    assert!(state.hovered_key.is_none());
    assert_eq!(state.slots.len(), 2);

    assert!(!state.sync(&[], policy, t0 + TICK_INTERVAL * 2));
    assert!(!state.initialized);
    assert!(!state.is_moving());
}

#[test]
fn stream_workspace_gap_and_edge_midpoint_hit_spans_cover_every_square() {
    let slots = vec![
        ws("1", true, true),
        ws("2", false, false),
        WorkspaceSlot {
            key: "stream-1".to_owned(),
            name: "Workstation".to_owned(),
            active: false,
            occupied: true,
            urgent: false,
            stream: true,
        },
    ];
    let frame = compute_frame(&slots, None, 24.0);
    let normal_gap = frame.squares[1].x - (frame.squares[0].x + frame.squares[0].width);
    let stream_gap = frame.squares[2].x - (frame.squares[1].x + frame.squares[1].width);
    assert_near(normal_gap, GAP, 1e-4, "ordinary gap");
    assert_near(stream_gap, GAP + dots::STREAM_GAP, 1e-4, "stream gap");
    assert!(frame.squares[2].stream);

    // Every square's visual span lies strictly inside its hit region, tiling 0..total_width.
    let mut cursor = 0.0;
    for (square, &hit_w) in frame.squares.iter().zip(&frame.hit_widths) {
        let hit_left = cursor;
        let hit_right = cursor + hit_w;
        assert!(
            hit_left <= square.x && square.x + square.width <= hit_right,
            "visual square [{}, {}] must stay inside hit span [{hit_left}, {hit_right}]",
            square.x,
            square.x + square.width
        );
        cursor = hit_right;
    }
    assert_near(cursor, frame.total_width, 1e-4, "hit spans tile track");
}

#[derive(Clone, Debug, PartialEq)]
enum SquareMsg {
    Activate(String),
    Hover(String, bool),
    ContainerHover(bool),
    Rested(String),
    Scroll(f32),
    ScrollEnd,
    Overview,
}

struct SquareHarness {
    slots: Vec<WorkspaceSlot>,
    state: OutputSquares,
    events: Vec<SquareMsg>,
    choices: Choices,
}

impl SquareHarness {
    fn new(slots: Vec<WorkspaceSlot>, choices: Choices) -> Self {
        let mut state = OutputSquares::default();
        state.sync(&slots, MotionPolicy::instant(), Instant::now());
        Self {
            slots,
            state,
            events: Vec::new(),
            choices,
        }
    }
}

impl Component for SquareHarness {
    type Message = SquareMsg;

    fn choices(&self, _session: Choices) -> Choices {
        self.choices
    }

    fn update(&mut self, msg: SquareMsg) {
        let now = Instant::now();
        match &msg {
            SquareMsg::Hover(key, inside) => {
                self.state
                    .set_hover(key, *inside, MotionPolicy::instant(), now);
            }
            SquareMsg::ContainerHover(false) => {
                self.state.clear_hover(MotionPolicy::instant(), now);
            }
            SquareMsg::Activate(_)
            | SquareMsg::ContainerHover(true)
            | SquareMsg::Rested(_)
            | SquareMsg::Scroll(_)
            | SquareMsg::ScrollEnd
            | SquareMsg::Overview => {}
        }
        self.events.push(msg);
    }

    fn view(&self, _: &Context) -> Vec<Surface<SquareMsg>> {
        let accent = meridian_toolkit::paint::ACCENT_TEXT;
        let widget = view(
            &self.slots,
            Some(&self.state),
            24.0,
            accent,
            Callbacks {
                activate: Box::new(|id| SquareMsg::Activate(id.to_owned())),
                hover: Box::new(|id, inside| SquareMsg::Hover(id.to_owned(), inside)),
                rested: Box::new(|id| SquareMsg::Rested(id.to_owned())),
                container_hover: Box::new(SquareMsg::ContainerHover),
                scroll: Box::new(|delta| SquareMsg::Scroll(delta.dy)),
                scroll_end: SquareMsg::ScrollEnd,
                overview: SquareMsg::Overview,
            },
        );
        vec![window(
            "workspace-squares-harness",
            WindowOptions::new(),
            widget,
        )]
    }
}

#[test]
fn driver_renders_exact_metrics_scheme_ink_urgent_and_stream_accent() {
    let mut slots = sample_slots(0);
    slots[2].urgent = true;
    let dark = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let dark_style = Style::new(dark);
    let driver = Driver::with_size(140.0, 32.0, move |_| SquareHarness::new(slots, dark));

    let active = driver
        .drawn_background_of_key(("square", "1".to_owned()))
        .expect("active square bar");
    assert_near(active.rect.width, 18.0, 1e-2, "drawn active w");
    assert_near(active.rect.height, 6.0, 1e-2, "drawn active h");
    assert_near(active.radii[0], 2.0, 1e-2, "drawn active r");
    assert_near(active.color[3], 1.0, 1e-3, "drawn active alpha");

    let occupied = driver
        .drawn_background_of_key(("square", "2".to_owned()))
        .expect("occupied square");
    assert_near(occupied.rect.width, 6.0, 1e-2, "drawn occupied w");
    assert_near(occupied.rect.height, 6.0, 1e-2, "drawn occupied h");
    assert_near(occupied.radii[0], 2.0, 1e-2, "drawn occupied r");
    assert_near(occupied.color[3], 0.44, 1e-3, "drawn occupied alpha");
    assert_near(occupied.rect.y, active.rect.y, 1e-3, "shared baseline");

    let empty_sq = driver
        .drawn_background_of_key(("square", "4".to_owned()))
        .expect("empty square");
    assert_near(empty_sq.rect.width, 5.04, 1e-2, "drawn empty w");
    assert_near(empty_sq.rect.height, 5.04, 1e-2, "drawn empty h");
    assert_near(empty_sq.radii[0], 2.0, 1e-2, "drawn empty r");
    assert_near(empty_sq.color[3], 0.20, 1e-3, "drawn empty alpha");

    let urgent = driver
        .drawn_background_of_key(("square", "3".to_owned()))
        .expect("urgent square");
    let expected_dark_accent = dark_style.glass_accent().color;
    assert_near(urgent.color[0], expected_dark_accent[0], 1e-2, "urgent R");
    assert_near(urgent.color[1], expected_dark_accent[1], 1e-2, "urgent G");
    assert_near(urgent.color[2], expected_dark_accent[2], 1e-2, "urgent B");

    // Light scheme adapts foreground ink dark and paints active stream bar in accent.
    let stream_slots = vec![
        ws("1", false, true),
        WorkspaceSlot {
            key: "stream-1".to_owned(),
            name: "Workstation".to_owned(),
            active: true,
            occupied: true,
            urgent: false,
            stream: true,
        },
    ];
    let light = Choices {
        scheme: Scheme::Light,
        glass: false,
        ..Choices::default()
    };
    let light_style = Style::new(light);
    let mut light_driver = Driver::with_size(140.0, 32.0, move |_| {
        SquareHarness::new(stream_slots, light)
    });
    let light_occ = light_driver
        .drawn_background_of_key(("square", "1".to_owned()))
        .expect("light occupied");
    assert!(light_occ.color[0] < 0.35, "light ink must be dark");
    assert_near(light_occ.color[3], 0.44, 1e-3, "light occupied alpha");

    let stream_bar = light_driver
        .drawn_background_of_key(("square", "stream-1".to_owned()))
        .expect("active stream bar");
    assert_near(stream_bar.rect.width, 18.0, 1e-2, "stream active w");
    assert_near(
        stream_bar.color[0],
        light_style.accent.color[0],
        1e-2,
        "stream R",
    );
    assert_near(
        stream_bar.color[1],
        light_style.accent.color[1],
        1e-2,
        "stream G",
    );
    assert_near(
        stream_bar.color[2],
        light_style.accent.color[2],
        1e-2,
        "stream B",
    );

    light_driver.press("Workspace Workstation, streamed");
    assert!(light_driver.with(|h| {
        h.events
            .contains(&SquareMsg::Activate("stream-1".to_owned()))
    }));
}

#[test]
fn driver_handles_click_hover_wheel_and_middle_click() {
    let slots = sample_slots(0);
    let frame = compute_frame(&slots, None, 24.0);
    let choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let mut driver = Driver::with_size(140.0, 32.0, move |_| SquareHarness::new(slots, choices));

    // Clicking by accessible name activates Workspace 2.
    driver.press("Workspace 2");
    assert!(driver.with(|h| h.events.contains(&SquareMsg::Activate("2".to_owned()))));

    let x_offset = BUTTON_MARGIN.left + BAR_SIDES;
    // Clicking near the right tip of the 18 px active bar still activates Workspace 1.
    let active_right_tip = x_offset + frame.squares[0].x + frame.squares[0].width - 1.0;
    driver.click_at(active_right_tip, 16.0);
    assert!(driver.with(|h| h.events.contains(&SquareMsg::Activate("1".to_owned()))));

    // Clicking in the gap closer to Workspace 3 activates Workspace 3 (zero dead gap).
    let gap_near_ws3 = x_offset + frame.squares[2].x - 1.0;
    driver.click_at(gap_near_ws3, 16.0);
    assert!(driver.with(|h| h.events.contains(&SquareMsg::Activate("3".to_owned()))));

    // Hovering occupied inactive lifts opacity to 60%; empty inactive lifts to 36%.
    let ws2_cx = x_offset + frame.squares[1].center_x;
    driver.pointer_move(ws2_cx, 16.0);
    let hovered_occ = driver
        .drawn_background_of_key(("square", "2".to_owned()))
        .expect("hovered occupied");
    assert_near(hovered_occ.color[3], 0.60, 1e-2, "hovered occupied 60%");

    let ws3_cx = x_offset + frame.squares[2].center_x;
    driver.pointer_move(ws3_cx, 16.0);
    let hovered_empty = driver
        .drawn_background_of_key(("square", "3".to_owned()))
        .expect("hovered empty");
    assert_near(hovered_empty.color[3], 0.36, 1e-2, "hovered empty 36%");

    // Middle-click emits Overview.
    driver.middle_click_at(ws2_cx, 16.0);
    assert!(driver.with(|h| h.events.contains(&SquareMsg::Overview)));

    // Pointer leave clears hover back to resting 44% and 20%.
    driver.pointer_leave();
    let rested_occ = driver
        .drawn_background_of_key(("square", "2".to_owned()))
        .expect("rested occupied");
    let rested_empty = driver
        .drawn_background_of_key(("square", "3".to_owned()))
        .expect("rested empty");
    assert_near(rested_occ.color[3], 0.44, 1e-2, "hover cleared occ");
    assert_near(rested_empty.color[3], 0.20, 1e-2, "hover cleared empty");
}

#[test]
fn callbacks_route_click_wheel_and_overview_for_workspace_squares() {
    use meridian_toolkit::ScrollDelta;

    use crate::bar::workspace_bars::{Event, WorkspaceIndicator, workspace_callbacks};

    let callbacks = workspace_callbacks("DP-1", WorkspaceIndicator::Squares);

    assert!(matches!(
        (callbacks.activate)("2"),
        Message::WorkspaceIndicator(WorkspaceIndicator::Squares, Event::Activate(out, id))
            if out == "DP-1" && id == "2"
    ));
    assert!(matches!(
        (callbacks.scroll)(ScrollDelta::new(0.0, 1.0).notches(true)),
        Message::Wheel(out, delta) if out == "DP-1" && delta.dy > 0.0 && delta.notches
    ));
    assert!(matches!(callbacks.scroll_end, Message::WheelEnd(out) if out == "DP-1"));
    assert!(matches!(
        callbacks.overview,
        Message::WorkspaceIndicator(WorkspaceIndicator::Squares, Event::Overview)
    ));

    let mut wheel = dots::Wheel::default();
    assert_eq!(wheel.push(ScrollDelta::new(0.0, 1.0).notches(true)), 1);
    assert_eq!(wheel.push(ScrollDelta::new(0.0, -1.0).notches(true)), -1);
}

#[test]
fn workspace_squares_stays_on_bar_during_overflow_alongside_optional_indicators() {
    assert!(super::super::applets::KEPT.contains(&"workspace-squares"));
    assert!(super::super::applets::KEPT.contains(&"workspace-bars"));
    assert!(super::super::applets::KEPT.contains(&"workspace-dots"));
    assert!(super::super::applets::KEPT.contains(&"workspaces"));
}
