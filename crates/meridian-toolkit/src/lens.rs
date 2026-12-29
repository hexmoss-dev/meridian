//! Interactive clear optical drag lenses: velocity-stretched glass lenses that
//! appear only while a control is pressed, dragged, or toggling, and disappear
//! completely at rest.

use std::time::{Duration, Instant};

use meridian_canvas::{
    Animation, Channel, Color, Curve, Glass as CanvasGlass, NodeData, NodeId, Rect, Rectangle,
    Shadow,
};
use meridian_motion::{MotionStyle, Spring};
use meridian_style::Style;

use crate::{
    controls,
    tree::Node,
    view::{BoxShadow, Glass},
};

/// Perpendicular distance outside a tab bar before an in-bar tab drag detaches
/// into a floating tear-off drag preview.
pub(crate) const TAB_TEAR_OFF_Y: f32 = 44.0;

const VELOCITY_REF: f32 = 900.0;
const VELOCITY_WINDOW: Duration = Duration::from_millis(80);
const STRETCH_SCALE: f32 = 1000.0;
const LENS_FLIGHT_PERIOD: f32 = 0.22;
const FALLBACK_FRAME_SECS: f32 = 1.0 / 60.0;

fn lens_spring(style: MotionStyle) -> Spring {
    match style {
        MotionStyle::DepthPeel => Spring::damped(0.14, 1.0),
        MotionStyle::MagneticFan => Spring::damped(0.14, 0.80),
        MotionStyle::StackLift => Spring::damped(0.13, 0.94),
    }
}

/// Clear refractive optical lens configuration attached to an interactive
/// control thumb or pill when [`Style::app_glass`] is enabled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HeldLens {
    pub(crate) glass: Glass,
    pub(crate) fill: Color,
    pub(crate) shadow: BoxShadow,
    pub(crate) lift_scale: (f32, f32),
    pub(crate) lift_y: f32,
    pub(crate) max_stretch_x: f32,
    pub(crate) max_squeeze_y: f32,
    pub(crate) flight_key: Option<u64>,
}

#[derive(Clone, Copy)]
struct LensSpec {
    lift_scale: (f32, f32),
    lift_y: f32,
    max_stretch_x: f32,
    max_squeeze_y: f32,
}

impl HeldLens {
    fn from_style_when(
        enabled: bool,
        style: &Style,
        spec: LensSpec,
        flight_key: Option<u64>,
    ) -> Option<Self> {
        if !enabled {
            return None;
        }
        let token = style.lens();
        Some(Self {
            glass: Glass::for_lens(style),
            fill: token.fill,
            shadow: controls::cast(token.depth),
            lift_scale: spec.lift_scale,
            lift_y: spec.lift_y,
            max_stretch_x: spec.max_stretch_x,
            max_squeeze_y: spec.max_squeeze_y,
            flight_key,
        })
    }

    pub(crate) fn slider_thumb(style: &Style) -> Option<Self> {
        let spec = match style.motion_style {
            MotionStyle::DepthPeel => LensSpec {
                lift_scale: (1.60, 1.25),
                lift_y: 0.0,
                max_stretch_x: 0.24,
                max_squeeze_y: 0.11,
            },
            MotionStyle::MagneticFan => LensSpec {
                lift_scale: (1.66, 1.28),
                lift_y: 0.0,
                max_stretch_x: 0.28,
                max_squeeze_y: 0.13,
            },
            MotionStyle::StackLift => LensSpec {
                lift_scale: (1.58, 1.22),
                lift_y: -2.5,
                max_stretch_x: 0.22,
                max_squeeze_y: 0.10,
            },
        };
        Self::from_style_when(style.app_glass() || style.glass, style, spec, None)
    }

    pub(crate) fn level_pill(style: &Style) -> Option<Self> {
        let spec = match style.motion_style {
            MotionStyle::DepthPeel => LensSpec {
                lift_scale: (1.12, 1.04),
                lift_y: 0.0,
                max_stretch_x: 0.22,
                max_squeeze_y: 0.08,
            },
            MotionStyle::MagneticFan => LensSpec {
                lift_scale: (1.15, 1.05),
                lift_y: 0.0,
                max_stretch_x: 0.26,
                max_squeeze_y: 0.10,
            },
            MotionStyle::StackLift => LensSpec {
                lift_scale: (1.12, 1.04),
                lift_y: -2.0,
                max_stretch_x: 0.20,
                max_squeeze_y: 0.07,
            },
        };
        Self::from_style_when(style.app_glass(), style, spec, None)
    }

    pub(crate) fn switch_thumb(style: &Style, on: bool) -> Option<Self> {
        let spec = match style.motion_style {
            MotionStyle::DepthPeel => LensSpec {
                lift_scale: (1.16, 1.08),
                lift_y: 0.0,
                max_stretch_x: 0.20,
                max_squeeze_y: 0.08,
            },
            MotionStyle::MagneticFan => LensSpec {
                lift_scale: (1.20, 1.10),
                lift_y: 0.0,
                max_stretch_x: 0.24,
                max_squeeze_y: 0.10,
            },
            MotionStyle::StackLift => LensSpec {
                lift_scale: (1.14, 1.06),
                lift_y: -1.5,
                max_stretch_x: 0.18,
                max_squeeze_y: 0.07,
            },
        };
        Self::from_style_when(style.app_glass(), style, spec, Some(u64::from(on)))
    }

    pub(crate) fn toggle_pill(style: &Style, chosen: usize) -> Option<Self> {
        let spec = match style.motion_style {
            MotionStyle::DepthPeel => LensSpec {
                lift_scale: (1.04, 1.04),
                lift_y: 0.0,
                max_stretch_x: 0.12,
                max_squeeze_y: 0.05,
            },
            MotionStyle::MagneticFan => LensSpec {
                lift_scale: (1.06, 1.05),
                lift_y: 0.0,
                max_stretch_x: 0.14,
                max_squeeze_y: 0.06,
            },
            MotionStyle::StackLift => LensSpec {
                lift_scale: (1.04, 1.04),
                lift_y: -1.5,
                max_stretch_x: 0.10,
                max_squeeze_y: 0.04,
            },
        };
        Self::from_style_when(style.app_glass(), style, spec, Some(chosen as u64))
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
    style: MotionStyle,
    speed: f64,
}

impl LensMotion {
    #[cfg(test)]
    pub(crate) fn new(x: f32, at: Instant) -> Self {
        Self::with_style(x, at, MotionStyle::DepthPeel)
    }

    #[cfg(test)]
    pub(crate) fn with_style(x: f32, at: Instant, style: MotionStyle) -> Self {
        Self {
            samples: vec![(at, x)],
            last_step: at,
            stretch: 0.0,
            stretch_velocity: 0.0,
            style,
            speed: 1.0,
        }
    }

    pub(crate) fn with_pace(x: f32, at: Instant, pace: crate::draw::Pace) -> Self {
        Self {
            samples: vec![(at, x)],
            last_step: at,
            stretch: 0.0,
            stretch_velocity: 0.0,
            style: pace.effective_style(),
            speed: pace.spatial_pace(),
        }
    }

    pub(crate) fn set_pace(&mut self, pace: crate::draw::Pace) {
        self.style = pace.effective_style();
        self.speed = pace.spatial_pace();
    }

    pub(crate) fn moved(&mut self, x: f32, at: Instant) -> u16 {
        self.samples
            .retain(|&(when, _)| at.saturating_duration_since(when) <= VELOCITY_WINDOW);
        self.samples.push((at, x));
        let velocity_x = self.horizontal_velocity();
        self.advance(target_stretch(velocity_x), at)
    }

    /// Steps stationary decay so a held control relaxes back to neutral stretch
    /// once pointer movement stops; returns whether another frame tick is needed.
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        self.samples
            .retain(|&(when, _)| now.saturating_duration_since(when) <= VELOCITY_WINDOW);
        let velocity_x = self.horizontal_velocity();
        let target = target_stretch(velocity_x);
        if self.stretch <= 1e-3
            && self.stretch_velocity.abs() <= 1e-3
            && target <= 1e-3
            && self.samples.len() < 2
        {
            self.stretch = 0.0;
            self.stretch_velocity = 0.0;
            self.last_step = now;
            return false;
        }
        let _ = self.advance(target, now);
        if self.stretch <= 1e-3 && self.stretch_velocity.abs() <= 1e-3 && target <= 1e-3 {
            self.stretch = 0.0;
            self.stretch_velocity = 0.0;
            return self.samples.len() >= 2 && velocity_x.abs() > 1.0;
        }
        true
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
        if !self.speed.is_finite() || self.speed <= 0.0 {
            self.stretch = f64::from(target).clamp(0.0, 1.0);
            self.stretch_velocity = 0.0;
            self.last_step = at;
            return self.quantized();
        }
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
            let (next_away, next_vel) =
                lens_spring(self.style)
                    .at_speed(self.speed)
                    .after(away, self.stretch_velocity, dt);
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

/// Returns vertical lift offset (`px`, negative lifts upward) for a held or
/// in-flight control lens under presets that detach vertically.
pub(crate) fn effective_lift_y<M>(node: &Node<M>, reduced_motion: bool) -> f32 {
    if reduced_motion {
        return 0.0;
    }
    let Some(lens) = node.look.held_lens else {
        return 0.0;
    };
    if node.touched.held || node.touched.lens_drag_x.is_some() {
        lens.lift_y
    } else if node.sent.lens_flight != LensFlight::Idle {
        lens.lift_y * 0.65
    } else {
        0.0
    }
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
mod tests;
