use meridian_applets::Lane;

use super::*;
use crate::dock::layout::{Piece, Sizing, Span, lay_out};

#[test]
fn moving_spring_tracks_magnification_smoothly_without_snapping() {
    let entering = moving_spring(true, true);
    let tracking = moving_spring(false, true);
    assert_eq!(entering, Spring::QUICK);
    assert_eq!(tracking, MAGNIFY_TRACK);
    assert!(tracking.response < entering.response);
    assert_eq!(moving_spring(false, false), Spring::SWIFT);
}

#[test]
fn subpixel_plate_bounds_progress_smoothly_without_integer_stepping() {
    let piece = Piece {
        width: 112.0,
        height: 120.0,
        fixed: false,
        room: 1.0,
        gap: 0.0,
        after: 0.0,
        lane: Lane::Center,
    };
    let pieces = [piece, piece, piece, piece];
    let base = Sizing {
        icon: 48.0,
        image: 96.0,
        fit: 1.0,
        grown: 1.0,
        pointer: None,
        bounce: 20.0,
        trailing: 0.0,
    };
    let span = Span {
        start: 0.0,
        end: 800.0,
        whole: false,
    };
    let at_rest = lay_out(&pieces, &base, span);
    let start = at_rest.slots[0].x;
    let end = at_rest.slots[3].x + piece.width * base.rest();

    let mut prev = plate_bounds(
        &pieces,
        &lay_out(
            &pieces,
            &Sizing {
                pointer: Some(start),
                ..base
            },
            span,
        ),
        800.0,
        true,
    );
    let mut x = start + 0.25;
    let mut fractional_steps = 0usize;
    while x <= end {
        let laid = lay_out(
            &pieces,
            &Sizing {
                pointer: Some(x),
                ..base
            },
            span,
        );
        let next = plate_bounds(&pieces, &laid, 800.0, true);
        let dleft = (next.0 - prev.0).abs();
        let dright = (next.1 - prev.1).abs();
        assert!(
            dleft < 0.75 && dright < 0.75,
            "plate bounds jumped at pointer={x:.2}: ({:.3}, {:.3}) -> ({:.3}, {:.3})",
            prev.0,
            prev.1,
            next.0,
            next.1
        );
        if dleft > 1e-4 && dleft < 0.99 || dright > 1e-4 && dright < 0.99 {
            fractional_steps += 1;
        }
        prev = next;
        x += 0.25;
    }
    assert!(
        fractional_steps > 200,
        "expected smooth sub-pixel plate movement, got {fractional_steps} fractional steps"
    );
}

struct ChannelTracker {
    sent: std::collections::HashMap<(&'static str, usize), [f32; 4]>,
    motions: std::collections::HashMap<(&'static str, usize), meridian_toolkit::canvas::Motion>,
}

impl ChannelTracker {
    fn new() -> Self {
        Self {
            sent: std::collections::HashMap::new(),
            motions: std::collections::HashMap::new(),
        }
    }

    fn update(
        &mut self,
        key: (&'static str, usize),
        channel: meridian_toolkit::canvas::Channel,
        target: [f32; 4],
        spring: Spring,
        now: std::time::Instant,
    ) {
        if let Some(&was) = self.sent.get(&key) {
            if was.map(f32::to_bits) != target.map(f32::to_bits) {
                let (val, vel) = self
                    .motions
                    .get(&key)
                    .map_or((was, [0.0; 4]), |m| (m.value(now), m.velocity(now)));
                let anim = meridian_toolkit::canvas::Animation {
                    node: meridian_toolkit::canvas::NodeId(std::num::NonZeroU32::MIN),
                    channel,
                    target,
                    velocity: None,
                    curve: meridian_toolkit::canvas::Curve::Spring {
                        response: spring.response as f32,
                    },
                    cookie: 0,
                };
                self.motions.insert(
                    key,
                    meridian_toolkit::canvas::Motion::new(&anim, val, vel, now, 1.0),
                );
                self.sent.insert(key, target);
            }
        } else {
            self.sent.insert(key, target);
        }
    }

    fn sample(&mut self, key: (&'static str, usize), now: std::time::Instant) -> [f32; 4] {
        if let Some(motion) = self.motions.get(&key) {
            let value = motion.value(now);
            if motion.done(now) {
                self.motions.remove(&key);
            }
            value
        } else {
            self.sent[&key]
        }
    }
}

fn two_island_pieces(icon_w: f32, icon_h: f32) -> [Piece; 10] {
    let icon = Piece {
        width: icon_w,
        height: icon_h,
        fixed: false,
        room: 1.0,
        gap: 0.0,
        after: 0.0,
        lane: Lane::Center,
    };
    let line = Piece {
        width: super::super::ISLAND_GAP + 2.0 * PLATE_PADDING,
        height: 0.0,
        fixed: true,
        room: 1.0,
        gap: 0.0,
        after: 0.0,
        lane: Lane::Center,
    };
    [icon, icon, icon, icon, icon, icon, icon, line, icon, icon]
}

fn two_island_ends(pieces: &[Piece], laid: &Laid, subpixel: bool) -> [(f32, f32); 2] {
    let mut ends = Vec::new();
    let mut run: Option<(f32, f32)> = None;
    for (slot, piece) in laid.slots.iter().zip(pieces) {
        if piece.fixed {
            ends.extend(run.take());
            continue;
        }
        let raw_left = slot.x - slot.gap;
        let raw_right = slot.x + piece.width * slot.scale + slot.after;
        let (left, right) = if subpixel {
            (raw_left - PLATE_PADDING, raw_right + PLATE_PADDING)
        } else {
            (
                raw_left.floor() - PLATE_PADDING,
                raw_right.ceil() + PLATE_PADDING,
            )
        };
        run = Some(run.map_or((left, right), |(start, _)| (start, right)));
    }
    if let Some(last) = run {
        ends.push(last);
    }
    [ends[0], ends[1]]
}

fn push_two_island_targets(
    tracker: &mut ChannelTracker,
    pieces: &[Piece],
    laid: &Laid,
    subpixel: bool,
    spring: Spring,
    now: std::time::Instant,
) {
    use meridian_toolkit::canvas::Channel;

    for (island, &(left, right)) in two_island_ends(pieces, laid, subpixel).iter().enumerate() {
        tracker.update(
            ("plate_x", island),
            Channel::Translation,
            [left, 0.0, 0.0, 0.0],
            spring,
            now,
        );
        tracker.update(
            ("plate_w", island),
            Channel::Bounds,
            [0.0, 0.0, right - left, 68.0],
            spring,
            now,
        );
    }
    for (idx, (slot, piece)) in laid.slots.iter().zip(pieces).enumerate() {
        if piece.fixed {
            continue;
        }
        let outer_x = slot.x - piece.width * (1.0 - slot.scale) / 2.0;
        let inner_x = (1.0 - slot.scale) * piece.width / 2.0;
        tracker.update(
            ("icon_outer_x", idx),
            Channel::Translation,
            [outer_x, 0.0, 0.0, 0.0],
            spring,
            now,
        );
        tracker.update(
            ("icon_inner_x", idx),
            Channel::Translation,
            [inner_x, 0.0, 0.0, 0.0],
            spring,
            now,
        );
        tracker.update(
            ("icon_scale", idx),
            Channel::Scale,
            [slot.scale, slot.scale, 0.0, 0.0],
            spring,
            now,
        );
    }
}

fn sample_island_errors(
    tracker: &mut ChannelTracker,
    icon_w: f32,
    now: std::time::Instant,
) -> ((f64, f64), f64, f64) {
    let p0_l = f64::from(tracker.sample(("plate_x", 0), now)[0]);
    let p0_r = p0_l + f64::from(tracker.sample(("plate_w", 0), now)[2]);
    let p1_l = f64::from(tracker.sample(("plate_x", 1), now)[0]);
    let p1_r = p1_l + f64::from(tracker.sample(("plate_w", 1), now)[2]);
    let mut icon_edges = |idx: usize| {
        let left = f64::from(tracker.sample(("icon_outer_x", idx), now)[0])
            + f64::from(tracker.sample(("icon_inner_x", idx), now)[0]);
        let scale = f64::from(tracker.sample(("icon_scale", idx), now)[0]);
        (left, left + f64::from(icon_w) * scale)
    };
    let (i0_l, _) = icon_edges(0);
    let (_, i6_r) = icon_edges(6);
    let (i8_l, _) = icon_edges(8);
    let (_, i9_r) = icon_edges(9);
    let pad = f64::from(PLATE_PADDING);
    let edge_err = (p0_l - (i0_l - pad))
        .abs()
        .max((p0_r - (i6_r + pad)).abs())
        .max((p1_l - (i8_l - pad)).abs())
        .max((p1_r - (i9_r + pad)).abs());
    let expected_gap = f64::from(super::super::ISLAND_GAP + 2.0 * layout::SPACING);
    let gap_err = ((p1_l - p0_r) - expected_gap).abs();
    ((p0_l, p0_r), edge_err, gap_err)
}

#[test]
fn island_plates_stay_locked_to_icons_across_enter_sweep_and_leave() {
    use std::time::{Duration, Instant};

    let (icon_size, image_size) = (48.0_f32, 84.0_f32);
    let factor = image_size / icon_size;
    let icon_w = image_size + 8.0 * factor;
    let pieces = two_island_pieces(icon_w, image_size + 12.0 * factor);
    let span = Span {
        start: 0.0,
        end: 1646.0,
        whole: false,
    };
    let base = Sizing {
        icon: icon_size,
        image: image_size,
        fit: 1.0,
        grown: 1.0,
        pointer: None,
        bounce: 20.0,
        trailing: 0.0,
    };
    let t0 = Instant::now();
    let settle = meridian_motion::Animated::at(1.0)
        .toward(0.0, Spring::QUICK, t0)
        .ends()
        .saturating_duration_since(t0);
    let dt = Duration::from_micros(8333);

    // Fast enter sweep across 200ms -> pause past settle -> slow glide -> leave -> mid-shrink re-enter.
    let mut sequence: Vec<Option<f32>> = vec![None];
    sequence.extend((0..70).map(|step| Some(560.0 + step as f32 * 8.0)));
    sequence.extend(std::iter::repeat_n(Some(1112.0), 42));
    sequence.extend((1..=60).map(|step| Some(1112.0 - step as f32 * 0.25)));
    sequence.extend(std::iter::repeat_n(None, 10));
    sequence.extend((0..35).map(|step| Some(580.0 + step as f32 * 3.0)));

    let mut tracker = ChannelTracker::new();
    let (mut zoom, mut zoom_until, mut zoom_moved, mut prev_ptr) = (false, None, None, None);
    let (mut max_edge_err, mut max_gap_err, mut max_sweep_accel) = (0.0_f64, 0.0_f64, 0.0_f64);
    let (mut prev_edges, mut prev_velocity) = ((0.0_f64, 0.0_f64), (0.0_f64, 0.0_f64));

    for (frame, &ptr) in sequence.iter().enumerate() {
        let now = t0 + dt * frame as u32;
        if let Some(until) = zoom_until
            && now >= until
        {
            zoom_until =
                super::super::zoom_remaining(zoom_moved.take(), now, settle).map(|left| now + left);
        }
        if ptr.is_some() != zoom {
            zoom = ptr.is_some();
            zoom_moved = None;
            zoom_until = Some(now + settle);
        } else if zoom && zoom_until.is_some() && ptr != prev_ptr {
            zoom_moved = Some(now);
        }
        prev_ptr = ptr;

        let spring = moving_spring(zoom_until.is_some(), zoom);
        let laid = lay_out(
            &pieces,
            &Sizing {
                pointer: ptr.filter(|_| zoom),
                ..base
            },
            span,
        );
        push_two_island_targets(&mut tracker, &pieces, &laid, zoom, spring, now);
        let (edges, edge_err, gap_err) = sample_island_errors(&mut tracker, icon_w, now);
        max_edge_err = max_edge_err.max(edge_err);
        max_gap_err = max_gap_err.max(gap_err);
        if frame > 2 {
            let velocity = (edges.0 - prev_edges.0, edges.1 - prev_edges.1);
            if (10..70).contains(&frame) {
                max_sweep_accel = max_sweep_accel.max(
                    (velocity.0 - prev_velocity.0)
                        .abs()
                        .max((velocity.1 - prev_velocity.1).abs()),
                );
            }
            prev_velocity = velocity;
        } else if frame == 2 {
            prev_velocity = (edges.0 - prev_edges.0, edges.1 - prev_edges.1);
        }
        prev_edges = edges;
    }
    assert!(max_edge_err < 0.05, "plate detached by {max_edge_err:.3}px");
    assert!(
        max_gap_err < 0.05,
        "island gap drifted by {max_gap_err:.3}px"
    );
    assert!(
        max_sweep_accel < 2.5,
        "mid-sweep lurch {max_sweep_accel:.2}px/frame"
    );
}

#[test]
fn launch_bounce_keeps_inner_node_mounted_across_launch_and_landing() {
    use meridian_toolkit::{
        Context, button,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    struct Probe {
        bounce: Option<((f32, f32), u32)>,
    }

    impl Component for Probe {
        type Message = Option<((f32, f32), u32)>;

        fn update(&mut self, bounce: Self::Message) {
            self.bounce = bounce;
        }

        fn view(&self, _cx: &Context) -> Vec<Surface<Self::Message>> {
            let inner: View<Self::Message> = button("Browser").on_press(self.bounce).into();
            vec![window(
                "dock",
                WindowOptions::new(),
                wrap_bounce(inner, self.bounce),
            )]
        }
    }

    let mut driver = Driver::with_size(200.0, 200.0, |_| Probe { bounce: None });
    driver.focus("Browser");
    assert_eq!(driver.focused().as_deref(), Some("Browser"));

    driver.send(Some(((0.0, -20.0), 0)));
    assert_eq!(
        driver.focused().as_deref(),
        Some("Browser"),
        "starting launch bounce must not remount inner dock icon"
    );

    driver.send(Some(((0.0, -20.0), 1)));
    assert_eq!(driver.focused().as_deref(), Some("Browser"));

    driver.send(None);
    assert_eq!(
        driver.focused().as_deref(),
        Some("Browser"),
        "landing launch bounce must not remount inner dock icon"
    );
}

#[test]
fn plateless_dock_content_keeps_inner_node_mounted_across_sunk_changes() {
    use meridian_toolkit::{
        Context, button,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    struct Probe {
        look: Look,
        sunk: f32,
    }

    impl Component for Probe {
        type Message = f32;

        fn update(&mut self, sunk: f32) {
            self.sunk = sunk;
        }

        fn view(&self, _cx: &Context) -> Vec<Surface<Self::Message>> {
            let content: View<Self::Message> = overlay![button("DockItem").on_press(self.sunk)]
                .expand()
                .offset(0.0, self.sunk)
                .into();
            vec![window(
                "dock",
                WindowOptions::new(),
                wrap_dock_content(content, self.look, edge::Shade::Dark, false),
            )]
        }
    }

    for look in [Look::Transparent, Look::AppColor] {
        let mut driver = Driver::with_size(300.0, 120.0, |_| Probe { look, sunk: 0.0 });
        driver.focus("DockItem");
        driver.send(64.0);
        assert_eq!(driver.focused().as_deref(), Some("DockItem"));
        driver.send(0.0);
        assert_eq!(driver.focused().as_deref(), Some("DockItem"));
    }
}

#[test]
fn input_area_is_empty_while_under_popup_with_no_edge_reveal_strip() {
    let bits = |(x, y, w, h): (f32, f32, f32, f32)| [x, y, w, h].map(f32::to_bits);
    let height = 92.0;
    let plate_top = 24.0;
    let ends = (500.0, 940.0);
    let span = (480.0, 480.0);

    // Hidden normally keeps a 1 px reveal strip at the screen edge.
    let hidden = compute_input_area(false, false, span, ends, height, plate_top, height);
    assert_eq!(bits(hidden), bits((500.0, 91.0, 440.0, 1.0)));

    // While yielding to an overlapping popup, the dock drops its input region
    // completely (0x0) whether hidden or active.
    let hidden_under_popup = compute_input_area(true, false, span, ends, height, plate_top, height);
    assert_eq!(bits(hidden_under_popup), bits((0.0, 0.0, 0.0, 0.0)));
    let active_under_popup = compute_input_area(true, true, span, ends, height, plate_top, 0.0);
    assert_eq!(bits(active_under_popup), bits((0.0, 0.0, 0.0, 0.0)));
}

#[test]
fn dock_plates_keep_neutral_glass_fill_while_dots_follow_ink() {
    use meridian_toolkit::{
        Context,
        style::{Choices, Scheme, Style},
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    struct PlateProbe;
    impl Component for PlateProbe {
        type Message = ();
        fn update(&mut self, (): ()) {}
        fn view(&self, cx: &Context) -> Vec<Surface<()>> {
            let scheme = edge::across(cx.style(), Edge::Bottom, empty())
                .min_size(220.0, 64.0)
                .key("scheme-plate");
            let floating = empty()
                .radius(17.0)
                .part(Tier::Bar)
                .min_size(220.0, 64.0)
                .key("floating-plate");
            let attached = edge::attached_animated(
                cx.style(),
                Edge::Bottom,
                ATTACHED_RADIUS,
                64.0,
                empty(),
                Spring::SWIFT,
            );
            vec![window(
                "dock-plates",
                WindowOptions::new(),
                overlay![scheme, floating, attached],
            )]
        }
    }

    let base_dark = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        glass_clarity: 0.5,
        glass_tint: 0.0,
        ..Choices::default()
    });
    let base_light = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        glass_clarity: 0.5,
        glass_tint: 0.0,
        ..Choices::default()
    });
    let flipped_light = base_dark.for_glass_polarity(true);

    // Dock plates keep their scheme-matched fill independent of ink polarity.
    assert_eq!(
        base_dark.glass(Tier::Bar).fill,
        flipped_light.glass(Tier::Bar).fill,
        "dark dock glass fill must stay stable across polarity flips"
    );
    assert_eq!(
        base_light.glass(Tier::Bar).fill,
        base_light.for_glass_polarity(false).glass(Tier::Bar).fill,
        "light dock glass fill must stay stable across polarity flips"
    );
    assert_eq!(
        base_dark.glass(Tier::Bar).fill,
        [0.0; 4],
        "dark dock glass fill must stay clear so shader contrast shapes tone"
    );
    assert!(
        base_light.glass(Tier::Bar).fill[3] > 0.0,
        "light dock glass keeps its subtle cool glass sheen"
    );
    assert_ne!(
        base_dark.glass(Tier::Bar).foreground,
        flipped_light.glass(Tier::Bar).foreground,
        "dock running-app dots and separators must follow adaptive ink polarity"
    );

    // Scheme, FloatingBar, Floating, and Attached dock looks propagate ON_BAR to sibling icons/dots.
    assert_eq!(foreground(Look::Scheme), Some(ON_BAR));
    assert_eq!(foreground(Look::FloatingBar), Some(ON_BAR));
    assert_eq!(foreground(Look::Floating), Some(ON_BAR));
    assert_eq!(foreground(Look::Attached), Some(ON_BAR));

    // Verify Scheme, floating, and attached dock plates lay out cleanly with glass on.
    let driver = Driver::with_size(320.0, 120.0, |_| PlateProbe);
    let default_bar = Style::new(Choices::default()).glass(Tier::Bar).fill;
    for key in ["scheme-plate", "floating-plate"] {
        let drawn = driver
            .drawn_background_of_key(key)
            .expect("light default dock plate paints subtle cool sheen");
        assert_eq!(drawn.color, default_bar);
        let glass = driver
            .drawn_glass_of_key(key)
            .expect("dock plate emits glass");
        assert_eq!(glass.frost, 2);
    }
}
