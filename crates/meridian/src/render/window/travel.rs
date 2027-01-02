use crate::{
    animation::{MotionStyle, Pose, scale_rect_around, scale_rect_around_center},
    geometry::{Logical, Point, Rectangle},
    workspaces::WorkspaceTravel,
};

pub(super) fn depth_peel_outgoing_transform(
    travel: WorkspaceTravel,
    style: MotionStyle,
    area: Rectangle<f64, Logical>,
) -> Option<(Point<f64, Logical>, f64)> {
    if style != MotionStyle::DepthPeel
        || travel.incoming
        || travel.reduced
        || (travel.travel_factor <= 1e-4 && travel.lift <= 1e-4)
    {
        return None;
    }
    let dist = travel.apart.abs().clamp(0.0, 1.0);
    let center = Point::from((
        area.loc.x + travel.offset + area.size.w * 0.5,
        area.loc.y + area.size.h * 0.5,
    ));
    Some((center, 1.0 - 0.10 * dist))
}

pub(in crate::render) fn apply_workspace_travel(
    pose: &mut Pose,
    travel: WorkspaceTravel,
    style: MotionStyle,
    depth: f64,
    area: Rectangle<f64, Logical>,
) {
    if travel.reduced || (travel.travel_factor <= 1e-4 && travel.lift <= 1e-4) {
        return;
    }
    match style {
        MotionStyle::DepthPeel => {
            if let Some((center, scale)) = depth_peel_outgoing_transform(travel, style, area) {
                pose.frame = scale_rect_around(pose.frame, center, scale);
            }
        }
        MotionStyle::MagneticFan => apply_magnetic_fan_travel(pose, travel, depth),
        MotionStyle::StackLift => {
            let up = travel.lift.max(travel.travel_factor).clamp(0.0, 1.25);
            pose.frame = scale_rect_around_center(pose.frame, 1.0 - 0.055 * up);
            pose.frame.loc.y -= 11.0 * up;
        }
    }
}

fn apply_magnetic_fan_travel(pose: &mut Pose, travel: WorkspaceTravel, depth: f64) {
    let speed = if travel.speed.is_finite() && travel.speed > 0.0 {
        travel.speed.max(0.01)
    } else {
        1.0
    };
    let norm_vel = (travel.velocity / speed).clamp(-6.0, 6.0);
    let dir = if travel.direction != 0.0 {
        travel.direction
    } else if norm_vel.abs() > 1e-4 {
        norm_vel.signum()
    } else {
        0.0
    };
    let drive = (dir + 0.18 * norm_vel).clamp(-1.5, 1.5);
    let bank_deg = (-2.6 * (drive / 1.45) * travel.travel_factor).clamp(-2.8, 2.8);
    pose.rotation += bank_deg.to_radians();
    pose.frame = scale_rect_around_center(pose.frame, 1.0 - 0.03 * travel.travel_factor);
    pose.frame.loc.y -= (8.0 + 4.0 * depth) * travel.travel_factor;
    pose.frame.loc.x += travel.apart * (28.0 * (depth - 0.5)) * travel.travel_factor;
}
