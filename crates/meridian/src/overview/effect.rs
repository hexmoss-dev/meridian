//! Overview enter and exit motion choreography: damped spring channels,
//! 1:1 scrub evaluators, anchored wallpaper breath, workspace strip unfurl,
//! and per-window trajectory poses for `DepthPeel`, `StackLift`, and
//! `MagneticFan`.

use std::{
    f64::consts::{PI, TAU},
    time::{Duration, Instant},
};

use crate::{
    animation::{Pose, Spring, mix, smoothstep},
    geometry::{Logical, Point, Rectangle},
    settings::MotionStyle,
};

const MAX_FAN_TILT_DEG: f64 = 2.5;
const ROTATION_SNAP_RAD: f64 = 1e-4;
// Snaps sub-pixel spring-tail tilts (under a quarter logical pixel at the
// card's farthest corner) back to the axis-aligned draw path.
const SUBPIXEL_ROTATION_PX: f64 = 0.25;
const WALLPAPER_BREATH_SCALE: f64 = 0.03;
/// Caps normalized scrub-release velocity (`progress / s`) handed off to
/// landing springs so fast touch swipes finish smoothly instead of slamming.
pub(super) const MAX_SCRUB_RELEASE_VELOCITY: f64 = 3.5;

pub(super) fn clamp_release_velocity(velocity: f64) -> f64 {
    velocity.clamp(-MAX_SCRUB_RELEASE_VELOCITY, MAX_SCRUB_RELEASE_VELOCITY)
}

/// Whether the active overview transition is opening or closing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Enter,
    Exit,
}

/// A delayed damped spring channel for one window, strip thumbnail, or backdrop veil.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Channel {
    spring: Spring,
    to: f64,
    away: f64,
    velocity: f64,
    start: Instant,
    length: Duration,
}

impl Channel {
    pub(super) fn at(value: f64, now: Instant) -> Self {
        Self {
            spring: Spring::SMOOTH,
            to: value,
            away: 0.0,
            velocity: 0.0,
            start: now,
            length: Duration::ZERO,
        }
    }

    pub(super) fn launch(
        from: f64,
        velocity: f64,
        to: f64,
        timing: ChannelTiming,
        speed: f64,
        now: Instant,
    ) -> Self {
        if !speed.is_finite() || speed <= 0.0 {
            return Self::at(to, now);
        }
        let pace = speed.max(0.01);
        let spring = timing.spring.at_speed(pace);
        let delay =
            Duration::try_from_secs_f64((timing.delay / pace).max(0.0)).unwrap_or(Duration::ZERO);
        let start = now.checked_add(delay).unwrap_or(now);
        let away = from - to;
        let settled = spring.settling(away, velocity);
        let length = if start.checked_add(settled).is_some() {
            settled
        } else {
            Duration::ZERO
        };
        Self {
            spring,
            to,
            away,
            velocity,
            start,
            length,
        }
    }

    /// Critically damped landing launch that caps excess flick velocity so
    /// critically damped channels do not overshoot past `to`.
    pub(super) fn landing(
        from: f64,
        velocity: f64,
        to: f64,
        timing: ChannelTiming,
        speed: f64,
        now: Instant,
    ) -> Self {
        if !speed.is_finite() || speed <= 0.0 {
            return Self::at(to, now);
        }
        let pace = speed.max(0.01);
        let spring = timing.spring.at_speed(pace);
        let away = from - to;
        let velocity = if spring.damping >= 0.999 && spring.response > 0.0 {
            let most = TAU / spring.response * away.abs();
            if away < 0.0 {
                velocity.min(most)
            } else if away > 0.0 {
                velocity.max(-most)
            } else {
                0.0
            }
        } else {
            velocity
        };
        Self::launch(from, velocity, to, timing, pace, now)
    }

    /// Impulse-driven critically damped Z-pop for `StackLift` enter, peaking near
    /// `1.0` around `0.060 s / speed` before decaying back to `0.0` within the
    /// window glide settle time.
    pub(super) fn stack_lift_impulse(speed: f64, now: Instant) -> Self {
        if !speed.is_finite() || speed <= 0.0 {
            return Self::at(0.0, now);
        }
        let pace = speed.max(0.01);
        Self::launch(
            0.0,
            44.95 * pace,
            0.0,
            ChannelTiming {
                delay: 0.0,
                spring: Spring::damped(0.38, 1.0),
            },
            pace,
            now,
        )
    }

    pub(super) fn value(&self, now: Instant) -> f64 {
        if self.done(now) {
            return self.to;
        }
        if now <= self.start {
            return self.to + self.away;
        }
        let dt = now.saturating_duration_since(self.start).as_secs_f64();
        self.to + self.spring.after(self.away, self.velocity, dt).0
    }

    pub(super) fn velocity(&self, now: Instant) -> f64 {
        if self.done(now) || now < self.start {
            return 0.0;
        }
        if now == self.start {
            return self.velocity;
        }
        let dt = now.saturating_duration_since(self.start).as_secs_f64();
        self.spring.after(self.away, self.velocity, dt).1
    }

    pub(super) fn done(&self, now: Instant) -> bool {
        let end = self.start.checked_add(self.length).unwrap_or(self.start);
        now >= end
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ChannelTiming {
    pub delay: f64,
    pub spring: Spring,
}

pub(super) fn reduced_timing() -> ChannelTiming {
    ChannelTiming {
        delay: 0.0,
        spring: Spring::damped(0.28, 1.0),
    }
}

pub(super) fn veil_timing(effect: MotionStyle) -> ChannelTiming {
    let response = match effect {
        MotionStyle::DepthPeel | MotionStyle::MagneticFan => 0.36,
        MotionStyle::StackLift => 0.35,
    };
    ChannelTiming {
        delay: 0.0,
        spring: Spring::damped(response, 1.0),
    }
}

pub(super) fn scrub_duration(effect: MotionStyle) -> f64 {
    match effect {
        MotionStyle::DepthPeel => 0.80,
        MotionStyle::StackLift => 0.82,
        MotionStyle::MagneticFan => 0.76,
    }
}

fn depth_peel_timing(direction: Direction, z: f64, is_focused: bool) -> ChannelTiming {
    match direction {
        Direction::Enter => ChannelTiming {
            delay: if is_focused { 0.115 } else { z * 0.085 },
            spring: Spring::damped(if is_focused { 0.42 } else { 0.37 }, 1.0),
        },
        Direction::Exit => ChannelTiming {
            delay: if is_focused { 0.0 } else { (1.0 - z) * 0.08 },
            spring: Spring::damped(if is_focused { 0.34 } else { 0.38 }, 1.0),
        },
    }
}

fn stack_lift_timing(direction: Direction, z: f64, is_focused: bool) -> ChannelTiming {
    match direction {
        Direction::Enter => ChannelTiming {
            delay: 0.125 + (1.0 - z) * 0.03,
            spring: Spring::damped(0.36, 0.96),
        },
        Direction::Exit => ChannelTiming {
            delay: if is_focused {
                0.0
            } else {
                0.06 + (1.0 - z) * 0.04
            },
            spring: Spring::damped(if is_focused { 0.31 } else { 0.37 }, 1.0),
        },
    }
}

fn magnetic_fan_timing(
    direction: Direction,
    is_focused: bool,
    target_center: Point<f64, Logical>,
    stage: Rectangle<f64, Logical>,
) -> ChannelTiming {
    let center = (
        stage.loc.x + stage.size.w * 0.5,
        stage.loc.y + stage.size.h * 0.54,
    );
    let dist_norm = ((target_center.x - center.0).hypot(target_center.y - center.1)
        / (stage.size.w * 0.55).max(1.0))
    .clamp(0.0, 1.0);
    let delay = if is_focused {
        0.0
    } else {
        0.025 + dist_norm * 0.065
    };
    let response = if is_focused { 0.34 } else { 0.37 };
    let damping = if direction == Direction::Enter {
        0.82
    } else {
        0.94
    };
    ChannelTiming {
        delay,
        spring: Spring::damped(response, damping),
    }
}

pub(super) fn window_timing(
    effect: MotionStyle,
    direction: Direction,
    z_norm: f64,
    is_focused: bool,
    target_center: Point<f64, Logical>,
    stage: Rectangle<f64, Logical>,
) -> ChannelTiming {
    let z = z_norm.clamp(0.0, 1.0);
    match effect {
        MotionStyle::DepthPeel => depth_peel_timing(direction, z, is_focused),
        MotionStyle::StackLift => stack_lift_timing(direction, z, is_focused),
        MotionStyle::MagneticFan => {
            magnetic_fan_timing(direction, is_focused, target_center, stage)
        }
    }
}

pub(super) fn strip_timing(
    effect: MotionStyle,
    direction: Direction,
    index: usize,
    count: usize,
) -> ChannelTiming {
    let center_dist = (index as f64 - count.saturating_sub(1) as f64 * 0.5).abs();
    match effect {
        MotionStyle::DepthPeel => ChannelTiming {
            delay: match direction {
                Direction::Enter => 0.06 + center_dist * 0.032,
                Direction::Exit => center_dist * 0.02,
            },
            spring: Spring::damped(0.34, 1.0),
        },
        MotionStyle::StackLift => match direction {
            Direction::Enter => ChannelTiming {
                delay: 0.14 + index as f64 * 0.018,
                spring: Spring::damped(0.34, 1.0),
            },
            Direction::Exit => ChannelTiming {
                delay: 0.0,
                spring: Spring::damped(0.24, 1.0),
            },
        },
        MotionStyle::MagneticFan => ChannelTiming {
            delay: center_dist * 0.035,
            spring: Spring::damped(
                0.32,
                if direction == Direction::Enter {
                    0.80
                } else {
                    0.94
                },
            ),
        },
    }
}

/// Evaluates a channel's proportional 1:1 progress at normalized scrub value
/// `u` in `[0, 1]`, preserving per-channel stagger leads without spring
/// front-loading.
pub(super) fn scrub_channel(
    effect: MotionStyle,
    direction: Direction,
    u: f64,
    timing: ChannelTiming,
) -> f64 {
    let u = u.clamp(0.0, 1.0);
    if u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    let lead = (timing.delay / scrub_duration(effect)).clamp(0.0, 0.35);
    let span = 1.0 - lead;
    match direction {
        Direction::Enter => ((u - lead) / span).clamp(0.0, 1.0),
        Direction::Exit => 1.0 - (((1.0 - u) - lead) / span).clamp(0.0, 1.0),
    }
}

/// Approximate derivative `d(channel)/du` at scrub progress `u` for smooth
/// velocity handoff when a scrub gesture is released.
pub(super) fn scrub_slope(
    effect: MotionStyle,
    direction: Direction,
    u: f64,
    timing: ChannelTiming,
) -> f64 {
    const EPS: f64 = 0.002;
    let lo = (u - EPS).clamp(0.0, 1.0);
    let hi = (u + EPS).clamp(0.0, 1.0);
    if hi <= lo {
        return 1.0;
    }
    (scrub_channel(effect, direction, hi, timing) - scrub_channel(effect, direction, lo, timing))
        / (hi - lo)
}

/// Evaluates the `StackLift` Beat-1 detach pop elevation during a 1:1 scrub gesture.
pub(super) fn scrub_lift(effect: MotionStyle, direction: Direction, u: f64, p_win: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    if effect != MotionStyle::StackLift || direction != Direction::Enter || u <= 0.0 || u >= 1.0 {
        return 0.0;
    }
    let pop_up = smoothstep(0.0, 0.25, u);
    let glide_ease = smoothstep(0.16, 0.85, p_win.clamp(0.0, 1.0));
    (pop_up * (1.0 - glide_ease)).clamp(0.0, 1.0)
}

/// Anchored full-bleed wallpaper and blur/dim veil state for an overview frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropPose {
    /// Subtle `1.0 -> 1.03` wallpaper scale breath (`1.0` under reduced motion).
    pub wallpaper_scale: f64,
    /// Opacity of the blurred overview wallpaper texture (`0.0 -> 1.0`).
    pub blur_alpha: f32,
    /// Opacity of the translucent dim veil (`0.0 -> 1.0`).
    pub dim_alpha: f32,
}

pub(super) fn backdrop_pose(veil: f64, reduced: bool) -> BackdropPose {
    let veil = veil.clamp(0.0, 1.0);
    BackdropPose {
        wallpaper_scale: if reduced {
            1.0
        } else {
            1.0 + WALLPAPER_BREATH_SCALE * veil
        },
        blur_alpha: smoothstep(0.0, 0.92, veil) as f32,
        dim_alpha: veil as f32,
    }
}

/// Per-thumbnail animation transform for the workspace strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripPose {
    pub offset_x: f64,
    pub offset_y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub alpha: f32,
}

impl StripPose {
    pub(super) const IDENTITY: Self = Self {
        offset_x: 0.0,
        offset_y: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        alpha: 1.0,
    };

    /// Transforms a resting strip thumbnail frame by this pose's scale and offset.
    pub fn applied(self, frame: Rectangle<f64, Logical>) -> Rectangle<f64, Logical> {
        let w = (frame.size.w * self.scale_x).max(1.0);
        let h = (frame.size.h * self.scale_y).max(1.0);
        Rectangle::new(
            (
                frame.loc.x + (frame.size.w - w) * 0.5 + self.offset_x,
                frame.loc.y + (frame.size.h - h) * 0.5 + self.offset_y,
            )
                .into(),
            (w, h).into(),
        )
    }
}

pub(super) fn compose_strip_pose(
    effect: MotionStyle,
    index: usize,
    count: usize,
    tp: f64,
    reduced: bool,
) -> StripPose {
    let clamped = tp.clamp(0.0, 1.0);
    if reduced {
        return StripPose {
            alpha: clamped as f32,
            ..StripPose::IDENTITY
        };
    }
    if (tp - 1.0).abs() <= 1e-4 {
        return StripPose::IDENTITY;
    }
    match effect {
        MotionStyle::DepthPeel => StripPose {
            offset_x: 0.0,
            offset_y: (1.0 - tp) * -48.0,
            scale_x: mix(0.86, 1.0, tp).max(0.2),
            scale_y: mix(0.70, 1.0, tp).max(0.2),
            alpha: smoothstep(0.0, 0.65, clamped) as f32,
        },
        MotionStyle::StackLift => {
            let scale = mix(0.91, 1.0, tp).max(0.2);
            StripPose {
                offset_x: 0.0,
                offset_y: (1.0 - tp) * -10.0,
                scale_x: scale,
                scale_y: scale,
                alpha: smoothstep(0.05, 0.75, clamped) as f32,
            }
        }
        MotionStyle::MagneticFan => {
            let center_signed = index as f64 - count.saturating_sub(1) as f64 * 0.5;
            let scale = mix(0.86, 1.0, tp).max(0.2);
            StripPose {
                offset_x: (1.0 - tp) * -center_signed * 22.0,
                offset_y: (1.0 - tp) * -26.0,
                scale_x: scale,
                scale_y: scale,
                alpha: smoothstep(0.0, 0.65, clamped) as f32,
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct WindowPoseContext {
    pub effect: MotionStyle,
    pub direction: Direction,
    pub z_norm: f64,
    pub is_focused: bool,
    pub stage: Rectangle<f64, Logical>,
    pub reduced: bool,
}

fn interpolate_window_frame(
    here: Rectangle<f64, Logical>,
    placed: Rectangle<f64, Logical>,
    p_win: f64,
) -> Rectangle<f64, Logical> {
    Rectangle::new(
        (
            mix(here.loc.x, placed.loc.x, p_win),
            mix(here.loc.y, placed.loc.y, p_win),
        )
            .into(),
        (
            mix(here.size.w, placed.size.w, p_win).max(1.0),
            mix(here.size.h, placed.size.h, p_win).max(1.0),
        )
            .into(),
    )
}

pub(super) fn compose_window_pose(
    ctx: WindowPoseContext,
    here: Pose,
    placed: Pose,
    p_win: f64,
    lift_val: f64,
) -> Pose {
    let p_unit = p_win.clamp(0.0, 1.0);
    if ctx.reduced {
        return Pose {
            alpha: placed.alpha * p_unit as f32,
            rotation: 0.0,
            ..placed
        };
    }
    let frame = interpolate_window_frame(here.frame, placed.frame, p_win);
    let alpha = mix(f64::from(here.alpha), f64::from(placed.alpha), p_unit) as f32;
    let round = mix(here.round, placed.round, p_unit);
    let bell = (PI * p_unit).sin();
    let (frame, mut rotation) = match ctx.effect {
        MotionStyle::DepthPeel => (
            apply_depth_peel_pose(frame, ctx.is_focused, ctx.z_norm, bell),
            0.0,
        ),
        MotionStyle::StackLift => (
            apply_stack_lift_pose(frame, ctx.direction, ctx.is_focused, bell, lift_val),
            0.0,
        ),
        MotionStyle::MagneticFan => apply_magnetic_fan(
            frame,
            here.frame,
            placed.frame,
            ctx.stage,
            ctx.is_focused,
            p_win,
            p_unit,
            bell,
        ),
    };
    let half_diag = 0.5 * frame.size.w.hypot(frame.size.h);
    if p_win <= 1e-4
        || (p_win - 1.0).abs() <= 1e-4
        || rotation.abs() < ROTATION_SNAP_RAD
        || rotation.abs() * half_diag < SUBPIXEL_ROTATION_PX
    {
        rotation = 0.0;
    }
    Pose {
        frame,
        alpha,
        round,
        rotation,
    }
}

fn apply_depth_peel_pose(
    mut frame: Rectangle<f64, Logical>,
    is_focused: bool,
    z_norm: f64,
    bell: f64,
) -> Rectangle<f64, Logical> {
    if is_focused {
        frame = scale_around_center(frame, 1.0 + 0.032 * bell);
        frame.loc.y -= 8.0 * bell;
    } else {
        let recede = 1.0 - (0.085 * (1.0 - z_norm * 0.6)) * bell;
        frame = scale_around_center(frame, recede);
        frame.loc.y += 10.0 * (1.0 - z_norm) * bell;
    }
    frame
}

fn apply_stack_lift_pose(
    mut frame: Rectangle<f64, Logical>,
    direction: Direction,
    is_focused: bool,
    bell: f64,
    lift_val: f64,
) -> Rectangle<f64, Logical> {
    match direction {
        Direction::Enter => {
            let lift = lift_val.max(0.0);
            frame = scale_around_center(frame, 1.0 + 0.048 * lift);
            frame.loc.y -= 9.0 * lift;
        }
        Direction::Exit if is_focused => {
            frame = scale_around_center(frame, 1.0 + 0.032 * bell);
            frame.loc.y -= 6.0 * bell;
        }
        Direction::Exit => {
            frame = scale_around_center(frame, 1.0 - 0.042 * bell);
            frame.loc.y += 8.0 * bell;
        }
    }
    frame
}

#[expect(
    clippy::too_many_arguments,
    reason = "computes curved radial arc trajectory and mid-flight tilt for one MagneticFan window"
)]
fn apply_magnetic_fan(
    mut frame: Rectangle<f64, Logical>,
    desktop: Rectangle<f64, Logical>,
    target: Rectangle<f64, Logical>,
    stage: Rectangle<f64, Logical>,
    is_focused: bool,
    p_win: f64,
    p_unit: f64,
    bell: f64,
) -> (Rectangle<f64, Logical>, f64) {
    if is_focused {
        frame = scale_around_center(frame, 1.0 + 0.028 * bell);
        return (frame, (-0.65 * bell).to_radians());
    }
    let c0 = rect_center(desktop);
    let c1 = rect_center(target);
    let stage_center = (
        stage.loc.x + stage.size.w * 0.5,
        stage.loc.y + stage.size.h * 0.54,
    );
    let dx = c1.x - c0.x;
    let dy = c1.y - c0.y;
    let dist = dx.hypot(dy);
    let out_x = c1.x - stage_center.0;
    let out_y = c1.y - stage_center.1;
    let out_len = out_x.hypot(out_y).max(1.0);
    let (mut nx, mut ny) = if dist > 4.0 {
        (-dy / dist, dx / dist)
    } else {
        (out_x / out_len, out_y / out_len)
    };
    if nx * out_x + ny * out_y < 0.0 {
        nx = -nx;
        ny = -ny;
    }
    let arc_amp = (52.0 + dist * 0.14).clamp(52.0, 98.0);
    frame.loc.x += nx * arc_amp * bell;
    frame.loc.y += ny * arc_amp * bell;
    let side_sign = if out_x >= 0.0 { 1.0 } else { -1.0 };
    let side_share = (out_x.abs() / (stage.size.w * 0.4).max(1.0)).clamp(0.0, 1.0);
    let tilt_deg = (1.8 + 0.7 * side_share) * side_sign;
    let overshoot_tail = -(p_win - p_unit) * 14.0 * side_sign;
    let deg = (tilt_deg * bell + overshoot_tail).clamp(-MAX_FAN_TILT_DEG, MAX_FAN_TILT_DEG);
    (frame, deg.to_radians())
}

fn rect_center(rect: Rectangle<f64, Logical>) -> Point<f64, Logical> {
    Point::from((
        rect.loc.x + rect.size.w * 0.5,
        rect.loc.y + rect.size.h * 0.5,
    ))
}

fn scale_around_center(rect: Rectangle<f64, Logical>, scale: f64) -> Rectangle<f64, Logical> {
    let w = (rect.size.w * scale).max(1.0);
    let h = (rect.size.h * scale).max(1.0);
    Rectangle::new(
        (
            rect.loc.x + (rect.size.w - w) * 0.5,
            rect.loc.y + (rect.size.h - h) * 0.5,
        )
            .into(),
        (w, h).into(),
    )
}

#[cfg(test)]
mod tests;
