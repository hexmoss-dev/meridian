//! Interactive clear optical drag lenses: velocity-stretched glass lenses that
//! appear only while a control is pressed, dragged, or toggling, and disappear
//! completely at rest.

use std::time::{Duration, Instant};

use meridian_canvas::{
    Animation, Channel, Color, Curve, Glass as CanvasGlass, NodeData, NodeId, Rect, Rectangle,
    Shadow,
};
use meridian_motion::Spring;
use meridian_style::{Style, Tier};

use crate::{
    controls,
    tree::Node,
    view::{BoxShadow, Glass},
};

/// Perpendicular distance outside a tab bar before an in-bar tab drag detaches
/// into a floating tear-off drag preview.
pub(crate) const TAB_TEAR_OFF_Y: f32 = 44.0;

const LENS_SPRING: Spring = Spring::new(0.14);
const VELOCITY_REF: f32 = 900.0;
const VELOCITY_WINDOW: Duration = Duration::from_millis(80);
const STRETCH_SCALE: f32 = 1000.0;
const LENS_FLIGHT_PERIOD: f32 = 0.22;
const FALLBACK_FRAME_SECS: f32 = 1.0 / 60.0;

/// Clear refractive optical lens configuration attached to an interactive
/// control thumb, pill, or tab capsule when [`Style::app_glass`] is enabled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HeldLens {
    pub(crate) glass: Glass,
    pub(crate) fill: Color,
    pub(crate) shadow: BoxShadow,
    pub(crate) lift_scale: (f32, f32),
    pub(crate) max_stretch_x: f32,
    pub(crate) max_squeeze_y: f32,
    pub(crate) flight_key: Option<u64>,
}

impl HeldLens {
    fn from_style(
        style: &Style,
        lift_scale: (f32, f32),
        max_stretch_x: f32,
        max_squeeze_y: f32,
        flight_key: Option<u64>,
    ) -> Option<Self> {
        if !style.app_glass() {
            return None;
        }
        let token = style.lens();
        Some(Self {
            glass: Glass::for_lens(style),
            fill: token.fill,
            shadow: controls::cast(token.depth),
            lift_scale,
            max_stretch_x,
            max_squeeze_y,
            flight_key,
        })
    }

    pub(crate) fn slider_thumb(style: &Style) -> Option<Self> {
        Self::from_style(
            style,
            (controls::HELD_KNOB, controls::HELD_KNOB),
            0.24,
            0.11,
            None,
        )
    }

    pub(crate) fn level_pill(style: &Style) -> Option<Self> {
        Self::from_style(style, (1.08, 1.06), 0.22, 0.08, None)
    }

    pub(crate) fn switch_thumb(style: &Style, on: bool) -> Option<Self> {
        Self::from_style(style, (1.16, 1.08), 0.20, 0.08, Some(u64::from(on)))
    }

    pub(crate) fn toggle_pill(style: &Style, chosen: usize) -> Option<Self> {
        Self::from_style(style, (1.04, 1.04), 0.12, 0.05, Some(chosen as u64))
    }

    pub(crate) fn tab_capsule(style: &Style) -> Option<Self> {
        if !style.app_glass() {
            return None;
        }
        let bar_glass = style.app_glass_surface(Tier::Bar);
        let lens_token = style.lens();
        Some(Self {
            glass: Glass::for_tier(style, Tier::Bar),
            fill: bar_glass.fill,
            shadow: controls::cast(lens_token.depth),
            lift_scale: (1.03, 1.03),
            max_stretch_x: 0.08,
            max_squeeze_y: 0.03,
            flight_key: None,
        })
    }
}

/// Lifecycle of a brief one-shot lens flight (such as clicking or toggling a
/// switch or segmented control) tracked by a compositor animation cookie.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum LensFlight {
    #[default]
    Idle,
    Armed,
    Active(u32),
}

/// Spring-damped horizontal drag stretch tracker for an active pointer or touch
/// press.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LensMotion {
    samples: Vec<(Instant, f32)>,
    last_step: Instant,
    stretch: f64,
    stretch_velocity: f64,
}

impl LensMotion {
    pub(crate) fn new(x: f32, at: Instant) -> Self {
        Self {
            samples: vec![(at, x)],
            last_step: at,
            stretch: 0.0,
            stretch_velocity: 0.0,
        }
    }

    pub(crate) fn moved(&mut self, x: f32, at: Instant) -> u16 {
        self.samples
            .retain(|&(when, _)| at.saturating_duration_since(when) <= VELOCITY_WINDOW);
        self.samples.push((at, x));
        let velocity_x = self.horizontal_velocity();
        self.advance(target_stretch(velocity_x), at)
    }

    pub(crate) fn quantized(&self) -> u16 {
        quantize_stretch(self.stretch as f32)
    }

    fn horizontal_velocity(&self) -> f32 {
        let (Some(&(first_at, first_x)), Some(&(last_at, last_x))) =
            (self.samples.first(), self.samples.last())
        else {
            return 0.0;
        };
        if self.samples.len() < 2 {
            return 0.0;
        }
        let dt = last_at.saturating_duration_since(first_at).as_secs_f32();
        let span = if dt > 1e-4 { dt } else { FALLBACK_FRAME_SECS };
        (last_x - first_x) / span
    }

    fn advance(&mut self, target: f32, at: Instant) -> u16 {
        let raw_dt = at.saturating_duration_since(self.last_step).as_secs_f64();
        let dt = if raw_dt > 0.0 {
            raw_dt.min(0.1)
        } else if (f64::from(target) - self.stretch).abs() > 1e-4 {
            f64::from(FALLBACK_FRAME_SECS)
        } else {
            0.0
        };
        self.last_step = at;
        if dt > 0.0 {
            let target = f64::from(target);
            let away = self.stretch - target;
            let (next_away, next_vel) = LENS_SPRING.after(away, self.stretch_velocity, dt);
            self.stretch = (target + next_away).clamp(0.0, 1.0);
            self.stretch_velocity = next_vel;
        }
        self.quantized()
    }
}

pub(crate) fn target_stretch(velocity_x: f32) -> f32 {
    if !velocity_x.is_finite() {
        return 0.0;
    }
    (1.0 - (-velocity_x.abs() / VELOCITY_REF).exp()).clamp(0.0, 1.0)
}

pub(crate) fn quantize_stretch(stretch: f32) -> u16 {
    (stretch.clamp(0.0, 1.0) * STRETCH_SCALE).round() as u16
}

/// Whether `node` should render its clear optical lens right now.
pub(crate) fn lens_active<M>(node: &Node<M>) -> bool {
    node.look.held_lens.is_some()
        && (node.touched.held
            || node.touched.lens_drag_x.is_some()
            || node.sent.lens_flight != LensFlight::Idle)
}

/// Computes the anisotropic `(scale_x, scale_y)` for `node`, incorporating
/// lens lift, spring-damped drag velocity stretch, toggle flight stretch, or
/// plain `held_scale` fallback when app glass is off.
pub(crate) fn effective_scale<M>(node: &Node<M>, sunk: f32, reduced_motion: bool) -> (f32, f32) {
    let base = node.look.scale * sunk;
    if reduced_motion {
        return (base, base);
    }
    if let Some(lens) = node.look.held_lens {
        if node.touched.held || node.touched.lens_drag_x.is_some() {
            let stretch = f32::from(node.touched.lens_stretch) / STRETCH_SCALE;
            let sx = lens.lift_scale.0 * (1.0 + lens.max_stretch_x * stretch);
            let sy = lens.lift_scale.1 * (1.0 - lens.max_squeeze_y * stretch);
            return (base * sx, base * sy);
        }
        if node.sent.lens_flight != LensFlight::Idle {
            let sx = 1.0 + lens.max_stretch_x * 0.65;
            let sy = 1.0 - lens.max_squeeze_y * 0.65;
            return (base * sx, base * sy);
        }
    }
    let held = node
        .look
        .held_scale
        .filter(|_| node.touched.held)
        .unwrap_or(1.0);
    (base * held, base * held)
}

/// Returns `(glass, fill, shadow)` canvas nodes when `node`'s clear optical
/// lens is active.
pub(crate) fn lens_layer_visuals<M>(
    node: &Node<M>,
    whole: Rect,
) -> Option<(NodeData, NodeData, NodeData)> {
    if !lens_active(node) {
        return None;
    }
    let lens = node.look.held_lens?;
    let radii = node.look.drawn_radii(whole.width, whole.height);
    let glass = NodeData::Glass(CanvasGlass {
        rect: whole,
        radii,
        opacity: lens.glass.opacity,
        contrast: lens.glass.contrast,
        frost: lens.glass.frost,
        fade: lens.glass.fade,
        at_edge: lens.glass.at_edge,
        behind_window: lens.glass.behind_window,
    });
    let fill = NodeData::Rectangle(Rectangle {
        rect: whole,
        radii,
        color: lens.fill,
        bottom: None,
        border: None,
    });
    let shadow = NodeData::Shadow(Shadow {
        rect: whole,
        radii,
        offset: lens.shadow.offset,
        blur: lens.shadow.blur,
        spread: lens.shadow.spread,
        color: lens.shadow.color,
        inset: lens.shadow.inset,
    });
    Some((glass, fill, shadow))
}

/// One-shot compositor animation cookie keeping a toggle flight lens alive
/// across the switch or segmented thumb glide, settling back to solid cleanly.
pub(crate) fn flight_animation(glass_id: NodeId, cookie: u32) -> Animation {
    Animation {
        node: glass_id,
        channel: Channel::Opacity,
        target: [1.0, 0.0, 0.0, 0.0],
        velocity: None,
        curve: Curve::Leap {
            height: [-0.04, 0.0, 0.0, 0.0],
            period: LENS_FLIGHT_PERIOD,
            leaps: 1,
        },
        cookie,
    }
}

/// Clamps a continuously dragged segmented-control pill within its track.
pub(crate) fn scrub_thumb_x(
    local_x: f32,
    grab_offset: f32,
    track_width: f32,
    thumb_width: f32,
) -> f32 {
    (local_x - grab_offset).clamp(0.0, (track_width - thumb_width).max(0.0))
}

/// Resolves the segment index whose horizontal span `[x, width]` owns
/// `center_x`, clamping cleanly to the ends.
pub(crate) fn scrub_segment_at(center_x: f32, slots: &[(f32, f32)]) -> Option<usize> {
    if slots.is_empty() {
        return None;
    }
    if center_x <= slots[0].0 {
        return Some(0);
    }
    for (idx, &(x, width)) in slots.iter().enumerate() {
        if center_x <= x + width {
            return Some(idx);
        }
    }
    Some(slots.len() - 1)
}

/// Clamps an in-bar dragged tab's local X inside its tab row.
pub(crate) fn in_bar_tab_x(local_x: f32, grab_offset: f32, row_width: f32, tab_width: f32) -> f32 {
    (local_x - grab_offset).clamp(0.0, (row_width - tab_width).max(0.0))
}

/// Whether vertical pointer coordinate `y` has crossed the perpendicular
/// tear-off threshold outside the tab bar's `[bar_top, bar_bottom]` span.
pub(crate) fn crossed_tear_off(y: f32, bar_top: f32, bar_bottom: f32, threshold: f32) -> bool {
    y < bar_top - threshold || y > bar_bottom + threshold
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        HeldLens, LensMotion, TAB_TEAR_OFF_Y, crossed_tear_off, in_bar_tab_x, scrub_segment_at,
        scrub_thumb_x, target_stretch,
    };
    use meridian_style::{Choices, Style};

    #[test]
    fn target_stretch_is_bounded_monotonic_and_safe_on_non_finite() {
        assert_eq!(target_stretch(0.0), 0.0);
        assert_eq!(target_stretch(f32::NAN), 0.0);
        assert_eq!(target_stretch(f32::INFINITY), 0.0);
        let slow = target_stretch(250.0);
        let fast = target_stretch(1500.0);
        let extreme = target_stretch(50_000.0);
        assert!(slow > 0.1 && slow < fast);
        assert!(fast < extreme && extreme <= 1.0);
        assert!((target_stretch(-900.0) - target_stretch(900.0)).abs() < 1e-6);
    }

    #[test]
    fn lens_motion_damps_velocity_stretch_and_relaxes_when_pointer_stops() {
        let t0 = Instant::now();
        let mut motion = LensMotion::new(0.0, t0);
        assert_eq!(motion.quantized(), 0);

        let step1 = motion.moved(40.0, t0 + Duration::from_millis(16));
        let step2 = motion.moved(90.0, t0 + Duration::from_millis(32));
        assert!(step1 > 0 && step2 > step1 && step2 <= 1000);

        // Holding pointer still lets the spring relax back toward zero.
        let mut relaxed = step2;
        for frame in 1..=12 {
            relaxed = motion.moved(90.0, t0 + Duration::from_millis(32 + frame * 16));
        }
        assert!(
            relaxed < step2 / 2,
            "spring must relax stretch when velocity drops to zero: peak={step2}, relaxed={relaxed}"
        );
    }

    #[test]
    fn held_lens_constructors_respect_app_glass_flag() {
        let on = Style::new(Choices {
            app: true,
            glass: true,
            glass_apps: true,
            ..Choices::default()
        });
        let off = Style::new(Choices {
            app: true,
            glass: true,
            glass_apps: false,
            ..Choices::default()
        });
        let master_off = Style::new(Choices {
            app: true,
            glass: false,
            glass_apps: true,
            ..Choices::default()
        });
        let shell_on = Style::new(Choices {
            app: false,
            glass: true,
            glass_apps: true,
            ..Choices::default()
        });

        let slider_lens = HeldLens::slider_thumb(&on).expect("slider lens when app_glass on");
        assert_eq!(slider_lens.glass.frost, 0);
        assert!(!slider_lens.glass.behind_window);
        let level_lens = HeldLens::level_pill(&on).expect("level lens when app_glass on");
        assert_eq!(level_lens.glass.frost, 0);
        let switch_lens = HeldLens::switch_thumb(&on, true).expect("switch lens when app_glass on");
        assert_eq!(switch_lens.glass.frost, 0);
        let toggle_lens = HeldLens::toggle_pill(&on, 1).expect("toggle lens when app_glass on");
        assert_eq!(toggle_lens.glass.frost, 0);
        let tab_lens = HeldLens::tab_capsule(&on).expect("tab glass when app_glass on");
        let bar_glass = on.app_glass_surface(meridian_style::Tier::Bar);
        assert_eq!(tab_lens.glass.frost, bar_glass.frost);
        assert!(tab_lens.glass.frost > 0);
        assert_eq!(tab_lens.fill, bar_glass.fill);
        assert!(!tab_lens.glass.behind_window);

        for disabled in [&off, &master_off, &shell_on] {
            assert!(HeldLens::slider_thumb(disabled).is_none());
            assert!(HeldLens::level_pill(disabled).is_none());
            assert!(HeldLens::switch_thumb(disabled, true).is_none());
            assert!(HeldLens::toggle_pill(disabled, 1).is_none());
            assert!(HeldLens::tab_capsule(disabled).is_none());
        }
    }

    #[test]
    fn scrub_and_in_bar_tab_geometry_clamp_and_detect_tear_off() {
        let slots = [(0.0, 90.0), (94.0, 90.0), (188.0, 90.0)];
        assert_eq!(scrub_segment_at(-10.0, &slots), Some(0));
        assert_eq!(scrub_segment_at(45.0, &slots), Some(0));
        assert_eq!(scrub_segment_at(120.0, &slots), Some(1));
        assert_eq!(scrub_segment_at(240.0, &slots), Some(2));
        assert_eq!(scrub_segment_at(400.0, &slots), Some(2));

        assert_eq!(scrub_thumb_x(-20.0, 10.0, 278.0, 90.0), 0.0);
        assert_eq!(scrub_thumb_x(400.0, 10.0, 278.0, 90.0), 188.0);
        assert_eq!(in_bar_tab_x(-10.0, 20.0, 360.0, 120.0), 0.0);
        assert_eq!(in_bar_tab_x(500.0, 20.0, 360.0, 120.0), 240.0);

        assert!(!crossed_tear_off(20.0, 0.0, 34.0, TAB_TEAR_OFF_Y));
        assert!(!crossed_tear_off(70.0, 0.0, 34.0, TAB_TEAR_OFF_Y));
        assert!(crossed_tear_off(80.0, 0.0, 34.0, TAB_TEAR_OFF_Y));
        assert!(crossed_tear_off(-45.0, 0.0, 34.0, TAB_TEAR_OFF_Y));
    }
}
