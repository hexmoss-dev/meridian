//! Meridian's own animations run on the springs the compositor's do, at
//! the speed set in the motion settings: what is timed here instead is at
//! speed 1.

use std::{
    hash::Hash,
    time::{Duration, Instant},
};

use meridian_config::groups::{Motion, MotionStyle as ConfigMotionStyle};
use meridian_motion::{Animated, MotionStyle, Spring};
use meridian_toolkit::{Side, WidgetMotion};

/// Which edge or origin a floating shell surface emerges from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceAnchor {
    Top,
    Bottom,
    Left,
    Right,
    Center,
}

impl SurfaceAnchor {
    pub(crate) const fn from_side(side: Side) -> Self {
        match side {
            Side::Bottom => Self::Top,
            Side::Top => Self::Bottom,
            Side::Right => Self::Left,
            Side::Left => Self::Right,
        }
    }
}

/// Per-preset entrance and exit transform for a shell surface or item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CardPose {
    pub(crate) offset: (f32, f32),
    pub(crate) scale: f32,
    pub(crate) turn: f32,
    pub(crate) lift: f32,
}

const CARD_LIFT_PX: f32 = 8.0;
const PILL_LIFT_PX: f32 = 4.0;
const FOLDER_CELL_LIFT_PX: f32 = 4.0;
const BANNER_LIFT_PX: f32 = 6.0;
const OSD_LIFT_PX: f32 = 6.0;

fn axis_offset(anchor: SurfaceAnchor, distance: f32) -> (f32, f32) {
    match anchor {
        SurfaceAnchor::Top => (0.0, -distance),
        SurfaceAnchor::Bottom | SurfaceAnchor::Center => (0.0, distance),
        SurfaceAnchor::Left => (-distance, 0.0),
        SurfaceAnchor::Right => (distance, 0.0),
    }
}

fn bank_turn(anchor: SurfaceAnchor, degrees: f32) -> f32 {
    match anchor {
        SurfaceAnchor::Top | SurfaceAnchor::Left => -degrees,
        SurfaceAnchor::Bottom | SurfaceAnchor::Right | SurfaceAnchor::Center => degrees,
    }
}

/// Whether spatial motion (bounces, staggered slides) plays under the current
/// settings.
pub fn spatial_enabled() -> bool {
    spatial_enabled_for(&crate::config::get())
}

pub(crate) fn spatial_enabled_for(motion: &Motion) -> bool {
    motion.animations && !motion.reduced_motion
}

pub(crate) fn effective_style(motion: &Motion) -> MotionStyle {
    if motion.reduced_motion {
        MotionStyle::DepthPeel
    } else {
        match motion.style {
            ConfigMotionStyle::DepthPeel => MotionStyle::DepthPeel,
            ConfigMotionStyle::MagneticFan => MotionStyle::MagneticFan,
            ConfigMotionStyle::StackLift => MotionStyle::StackLift,
        }
    }
}

/// How long what goes on `spring` still shows: next to nothing of it is
/// left once its response is up, or zero when animations are turned off.
#[cfg(test)]
pub(crate) fn lingers_for(motion: &Motion, spring: Spring) -> Duration {
    if !motion.animations {
        return Duration::ZERO;
    }
    let styled = spring
        .for_style(effective_style(motion))
        .at_speed(motion.speed);
    Duration::from_secs_f64(styled.response)
}

/// How long a transition on `spring` takes to come to rest at the configured
/// animation speed, or zero when animations are turned off.
pub fn settles(spring: Spring) -> Duration {
    settles_for(&crate::config::get(), spring)
}

pub(crate) fn settles_for(motion: &Motion, spring: Spring) -> Duration {
    if !motion.animations {
        return Duration::ZERO;
    }
    let now = Instant::now();
    let styled = spring
        .for_style(effective_style(motion))
        .at_speed(motion.speed);
    let fade = Animated::at(1.0).toward(0.0, styled, now);
    fade.ends().saturating_duration_since(now)
}

pub(crate) fn at_speed_for(motion: &Motion, msec: u32) -> u32 {
    (f64::from(msec) / motion.speed.max(0.01)).round() as u32
}

pub(crate) const fn search_card_spring(browsing: bool) -> Spring {
    if browsing {
        Spring::SMOOTH
    } else {
        Spring::SWIFT
    }
}

pub(crate) fn card_pose(style: MotionStyle, anchor: SurfaceAnchor) -> CardPose {
    match style {
        MotionStyle::DepthPeel => CardPose {
            offset: if anchor == SurfaceAnchor::Center {
                (0.0, 0.0)
            } else {
                axis_offset(anchor, 8.0)
            },
            scale: 0.95,
            turn: 0.0,
            lift: 0.0,
        },
        MotionStyle::MagneticFan => CardPose {
            offset: axis_offset(anchor, 16.0),
            scale: 0.92,
            turn: bank_turn(anchor, 1.6),
            lift: 0.0,
        },
        MotionStyle::StackLift => CardPose {
            offset: axis_offset(anchor, 10.0),
            scale: 0.96,
            turn: 0.0,
            lift: CARD_LIFT_PX,
        },
    }
}

pub(crate) fn pill_pose(style: MotionStyle, anchor: SurfaceAnchor) -> CardPose {
    match style {
        MotionStyle::DepthPeel => CardPose {
            offset: axis_offset(anchor, 4.0),
            scale: 0.95,
            turn: 0.0,
            lift: 0.0,
        },
        MotionStyle::MagneticFan => CardPose {
            offset: axis_offset(anchor, 10.0),
            scale: 0.92,
            turn: bank_turn(anchor, 1.2),
            lift: 0.0,
        },
        MotionStyle::StackLift => CardPose {
            offset: axis_offset(anchor, 6.0),
            scale: 0.96,
            turn: 0.0,
            lift: PILL_LIFT_PX,
        },
    }
}

pub(crate) fn launcher_card_pose(style: MotionStyle) -> CardPose {
    match style {
        MotionStyle::DepthPeel => CardPose {
            offset: (0.0, -8.0),
            scale: 0.94,
            turn: 0.0,
            lift: 0.0,
        },
        MotionStyle::MagneticFan => CardPose {
            offset: (0.0, 22.0),
            scale: 0.90,
            turn: 1.6,
            lift: 0.0,
        },
        MotionStyle::StackLift => CardPose {
            offset: (0.0, 14.0),
            scale: 0.95,
            turn: 0.0,
            lift: CARD_LIFT_PX,
        },
    }
}

fn grid_coords(
    index: usize,
    count: usize,
    columns: usize,
    max_rows: usize,
) -> (f32, f32, f32, f32) {
    let cols = columns.max(1);
    let rows = count.div_ceil(cols).clamp(1, max_rows);
    let col = (index % cols) as f32;
    let row = (index / cols).min(rows - 1) as f32;
    let cx = (cols as f32 - 1.0) * 0.5;
    let cy = (rows as f32 - 1.0) * 0.5;
    (col, row, cx, cy)
}

pub(crate) fn launcher_tile_pose(
    style: MotionStyle,
    index: usize,
    count: usize,
    columns: usize,
) -> CardPose {
    let (col, row, cx, cy) = grid_coords(index, count, columns, 5);
    match style {
        MotionStyle::DepthPeel => {
            let max_r = cx.hypot(cy).max(1.0);
            let d_norm = (col - cx).hypot(row - cy) / max_r;
            CardPose {
                offset: (0.0, -(4.0 + 4.0 * d_norm)),
                scale: 1.0,
                turn: 0.0,
                lift: 0.0,
            }
        }
        MotionStyle::MagneticFan => {
            let dx = ((cx - col) * 28.0).clamp(-84.0, 84.0);
            let dy = ((cy - row) * 24.0).clamp(-64.0, 64.0);
            CardPose {
                offset: (dx, dy),
                scale: 1.0,
                turn: 0.0,
                lift: 0.0,
            }
        }
        MotionStyle::StackLift => CardPose {
            offset: (0.0, 18.0 + row * 4.0),
            scale: 1.0,
            turn: 0.0,
            lift: 0.0,
        },
    }
}

pub(crate) fn folder_cell_pose(
    style: MotionStyle,
    index: usize,
    count: usize,
    columns: usize,
) -> CardPose {
    let (col, row, cx, cy) = grid_coords(index, count, columns, 6);
    match style {
        MotionStyle::DepthPeel => CardPose {
            offset: (0.0, 0.0),
            scale: 0.90,
            turn: 0.0,
            lift: 0.0,
        },
        MotionStyle::MagneticFan => {
            let dx = ((cx - col) * 18.0).clamp(-36.0, 36.0);
            let dy = ((cy - row) * 14.0).clamp(-28.0, 28.0);
            let turn = if cx > 0.0 {
                ((col - cx) / cx) * 3.0
            } else {
                0.0
            };
            CardPose {
                offset: (dx, dy),
                scale: 0.82,
                turn,
                lift: 0.0,
            }
        }
        MotionStyle::StackLift => CardPose {
            offset: (0.0, 12.0 + row * 3.0),
            scale: 0.92,
            turn: 0.0,
            lift: FOLDER_CELL_LIFT_PX,
        },
    }
}

pub(crate) fn banner_enter_pose(style: MotionStyle, width: f32) -> CardPose {
    match style {
        MotionStyle::DepthPeel => CardPose {
            offset: (width + 24.0, 0.0),
            scale: 1.0,
            turn: 0.0,
            lift: 0.0,
        },
        MotionStyle::MagneticFan => CardPose {
            offset: (width + 36.0, 10.0),
            scale: 1.0,
            turn: 1.8,
            lift: 0.0,
        },
        MotionStyle::StackLift => CardPose {
            offset: (width + 18.0, -8.0),
            scale: 1.0,
            turn: 0.0,
            lift: BANNER_LIFT_PX,
        },
    }
}

pub(crate) fn banner_exit_pose(
    style: MotionStyle,
    toward: f32,
    width: f32,
    spatial: bool,
) -> ((f32, f32), f32) {
    if !spatial {
        return ((0.0, 0.0), 0.0);
    }
    if toward < 0.0 {
        return match style {
            MotionStyle::DepthPeel => ((-120.0, 0.0), 0.0),
            MotionStyle::MagneticFan => ((-136.0, 10.0), -1.8),
            MotionStyle::StackLift => ((-116.0, -8.0), 0.0),
        };
    }
    match style {
        MotionStyle::DepthPeel => ((width + 24.0, 0.0), 0.0),
        MotionStyle::MagneticFan => ((width + 36.0, 10.0), 1.8),
        MotionStyle::StackLift => ((width + 18.0, -8.0), 0.0),
    }
}

pub(crate) fn subpage_pose(style: MotionStyle, from_right: bool) -> CardPose {
    let dir = if from_right { 1.0 } else { -1.0 };
    match style {
        MotionStyle::DepthPeel => CardPose {
            offset: (dir * 18.0, 0.0),
            scale: 0.98,
            turn: 0.0,
            lift: 0.0,
        },
        MotionStyle::MagneticFan => CardPose {
            offset: (dir * 28.0, 0.0),
            scale: 0.96,
            turn: dir * 1.0,
            lift: 0.0,
        },
        MotionStyle::StackLift => CardPose {
            offset: (dir * 20.0, 0.0),
            scale: 0.98,
            turn: 0.0,
            lift: PILL_LIFT_PX,
        },
    }
}

pub(crate) fn sibling_menu_pose(_style: MotionStyle) -> CardPose {
    CardPose {
        offset: (0.0, 0.0),
        scale: 0.985,
        turn: 0.0,
        lift: 0.0,
    }
}

pub(crate) fn banner_stack_scale(style: MotionStyle, stack_index: usize, spatial: bool) -> f32 {
    if !spatial || style != MotionStyle::DepthPeel {
        return 1.0;
    }
    1.0 - (stack_index.min(2) as f32) * 0.025
}

pub(crate) fn osd_pose(style: MotionStyle) -> CardPose {
    match style {
        MotionStyle::DepthPeel => CardPose {
            offset: (0.0, 0.0),
            scale: 0.95,
            turn: 0.0,
            lift: 0.0,
        },
        MotionStyle::MagneticFan => CardPose {
            offset: (0.0, 18.0),
            scale: 0.92,
            turn: 0.0,
            lift: 0.0,
        },
        MotionStyle::StackLift => CardPose {
            offset: (0.0, 14.0),
            scale: 0.96,
            turn: 0.0,
            lift: OSD_LIFT_PX,
        },
    }
}

pub(crate) fn notice_row_enter_y(style: MotionStyle, index: usize) -> f32 {
    let step = index.min(5) as f32;
    match style {
        MotionStyle::DepthPeel => -6.0 - step * 2.0,
        MotionStyle::MagneticFan => -10.0 - step * 3.5,
        MotionStyle::StackLift => -8.0 - step * 2.5,
    }
}

pub(crate) fn apply_fade_pose<W: WidgetMotion>(widget: W, pose: CardPose, spring: Spring) -> W {
    let scale = ((pose.scale - 1.0).abs() > 1e-4).then_some(pose.scale);
    let widget = widget.fade_pose(spring, scale, pose.offset.0, pose.offset.1, pose.turn);
    if pose.lift > 0.0 {
        widget.fade_lift(pose.lift)
    } else {
        widget
    }
}

pub(crate) fn apply_card_pose<W: WidgetMotion>(
    widget: W,
    style: MotionStyle,
    anchor: SurfaceAnchor,
    spring: Spring,
) -> W {
    apply_fade_pose(widget, card_pose(style, anchor), spring)
}

pub(crate) fn apply_pill_pose<W: WidgetMotion>(
    widget: W,
    style: MotionStyle,
    anchor: SurfaceAnchor,
    spring: Spring,
) -> W {
    apply_fade_pose(widget, pill_pose(style, anchor), spring)
}

pub(crate) fn apply_arrival_pose<W: WidgetMotion>(
    widget: W,
    pose: CardPose,
    spring: Spring,
    arrival: impl Hash + Copy,
) -> W {
    let mut widget = widget.animate(spring).enter_opacity(0.0, arrival);
    if pose.offset != (0.0, 0.0) {
        widget = widget.enter_from(pose.offset.0, pose.offset.1, arrival);
    }
    if (pose.scale - 1.0).abs() > 1e-4 {
        widget = widget.enter_scaled(pose.scale, arrival);
    }
    if pose.turn.abs() > 1e-4 {
        widget = widget.enter_turned(pose.turn, arrival);
    }
    if pose.lift > 0.0 {
        widget = widget.enter_lift(pose.lift, arrival);
    }
    widget
}

#[cfg(test)]
mod tests;
