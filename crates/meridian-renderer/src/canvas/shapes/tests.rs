use std::num::NonZeroU32;

use meridian_canvas::{FillRule, Path, Point};

use super::*;
use crate::gpu::testing::Gpu;

fn square() -> Path {
    let at = |x, y| Point { x, y };
    Path {
        elements: vec![
            PathElement::Move(at(0.0, 0.0)),
            PathElement::Line(at(10.0, 0.0)),
            PathElement::Line(at(10.0, 10.0)),
            PathElement::Line(at(0.0, 10.0)),
            PathElement::Close,
        ],
        paint: Paint::Fill {
            rule: FillRule::NonZero,
            color: [1.0, 0.0, 0.0, 1.0],
        },
    }
}

#[test]
fn coverage_is_kept_while_the_shape_and_what_shows_of_it_stay_the_same() {
    let mut gpu = Gpu::any().expect("a GPU");
    let mut rasterizer = Rasterizer::default();
    let mut shapes = Shapes::default();
    let node = (NodeId(NonZeroU32::new(1).expect("an id")), 0);
    let bounds = Rectangle::from_size((100, 100).into());
    let mut outlined = 0;
    let mut cover = |shapes: &mut Shapes, path: &Path, placed, bounds| {
        let shape = Shape::Path {
            elements: &path.elements,
            paint: &path.paint,
            placed,
        };
        shapes
            .coverage(
                &mut gpu.renderer,
                &mut rasterizer,
                (node, shape),
                bounds,
                || {
                    outlined += 1;
                    super::super::path::outlined(path, placed)
                },
            )
            .expect("rasterized")
            .expect("shown")
    };
    let path = square();
    let (first, shown) = cover(&mut shapes, &path, [2.0, 2.0, 0.25, 0.0], bounds);
    assert_eq!(shown, Rectangle::new((0, 0).into(), (21, 20).into()));

    let mut recoloured = square();
    recoloured.paint = Paint::Fill {
        rule: FillRule::NonZero,
        color: [0.0, 0.0, 1.0, 1.0],
    };
    let moved = Rectangle::new((-30, -5).into(), (100, 100).into());
    let (again, _) = cover(&mut shapes, &recoloured, [2.0, 2.0, 0.25, 0.0], moved);
    assert!(again.same(&first), "kept for another colour and place");

    let (shifted, _) = cover(&mut shapes, &path, [2.0, 2.0, 0.5, 0.0], bounds);
    assert!(
        !shifted.same(&first),
        "rasterized again a share of a pixel on"
    );
    assert_eq!(outlined, 2);

    shapes.keep_drawn();
    assert_eq!(shapes.kept.len(), 1);
    shapes.keep_drawn();
    assert!(shapes.kept.is_empty(), "let go once not drawn");
}

#[test]
fn of_a_large_shape_only_what_shows_is_kept() {
    let whole = Rectangle::from_size((5000, 300).into());
    let bounds = Rectangle::new((1000, 0).into(), (800, 600).into());
    assert_eq!(
        shown(whole, bounds),
        Some(Rectangle::new((1000, 0).into(), (800, 300).into()))
    );
    let small = Rectangle::from_size((300, 300).into());
    assert_eq!(shown(small, bounds), None);
    assert_eq!(
        shown(small, Rectangle::new((200, 200).into(), (800, 600).into())),
        Some(small)
    );
}
