use super::{Placing, Resize, Spot};
use crate::geometry::{Point, Scale};

fn at_one() -> Spot {
    Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(1.0),
        alpha: 1.0,
    }
}

#[test]
fn resize_between_rejects_non_positive_and_non_finite_scales() {
    let placing = |scale| Placing {
        offset: (0.0, 0.0),
        scale,
    };
    assert!(Resize::between(placing((0.0, 1.0)), placing((0.0, 1.0)), at_one()).is_none());
    assert!(Resize::between(placing((-1.0, 1.0)), placing((1.0, 1.0)), at_one()).is_none());
    assert!(Resize::between(placing((f64::NAN, 1.0)), placing((1.0, 1.0)), at_one()).is_none());
    assert!(
        Resize::between(placing((1.0, 1.0)), placing((f64::INFINITY, 1.0)), at_one()).is_none()
    );
    assert!(Resize::between(placing((1e-300, 1.0)), placing((1e20, 1.0)), at_one()).is_none());
    let collapsed =
        Resize::between(placing((1.0, 1.0)), placing((0.0, 0.5)), at_one()).expect("finite");
    assert!(collapsed.times.0.abs() < 1e-12 && (collapsed.times.1 - 0.5).abs() < 1e-12);
}

#[test]
fn nested_placing_clamps_offset_within_safe_i32_range() {
    use meridian_canvas::{Group, Point as CanvasPoint, Rect};

    let mut placing = Placing {
        offset: (0.0, 0.0),
        scale: (1.0, 1.0),
    };
    let group = Group {
        translation: CanvasPoint {
            x: -meridian_canvas::limits::COORDINATE,
            y: meridian_canvas::limits::COORDINATE,
        },
        scale: CanvasPoint {
            x: meridian_canvas::limits::SCALE,
            y: meridian_canvas::limits::SCALE,
        },
        ..Group::default()
    };
    for _ in 0..8 {
        placing = placing.within(&group);
    }
    assert!(
        placing.offset.0.abs() <= 1.0e8,
        "offset.x = {}",
        placing.offset.0
    );
    assert!(
        placing.offset.1.abs() <= 1.0e8,
        "offset.y = {}",
        placing.offset.1
    );

    let point = placing.at(
        -meridian_canvas::limits::COORDINATE,
        meridian_canvas::limits::COORDINATE,
    );
    assert!(point.0.abs() <= 1.0e8, "at.x = {}", point.0);
    assert!(point.1.abs() <= 1.0e8, "at.y = {}", point.1);

    let rect = placing.rect(Rect {
        x: -meridian_canvas::limits::COORDINATE,
        y: meridian_canvas::limits::COORDINATE,
        width: meridian_canvas::limits::COORDINATE,
        height: meridian_canvas::limits::COORDINATE,
    });
    assert!(rect.loc.x.abs() <= 1.0e8 && rect.loc.y.abs() <= 1.0e8);
    assert!(rect.size.w <= 1.0e8 && rect.size.h <= 1.0e8);
}
