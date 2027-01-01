mod bevel;
mod contrast;
mod lens;
mod optics;
mod sampling;

use std::fs::File;

use meridian_vulkan::Renderer;

use super::*;

fn placed(size: f64, radius: f64, opacity: f32) -> Placed {
    Placed {
        rect: Rectangle::new((0.0, 0.0).into(), (size, size).into()),
        radii: [radius; 4],
        opacity,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    }
}

fn renderer() -> Renderer {
    let node = crate::gpu::testing::test_node().map(|path| {
        let file = File::open(path).expect("the node opens");
        rustix::fs::fstat(&file).expect("the node stats").st_rdev
    });
    crate::gpu::open(node, true).expect("a renderer")
}

#[test]
fn fuse_glass_fallback_absorbs_matching_tint_and_leaves_unmatched_elements() {
    use crate::{
        geometry::Scale,
        rounded::{Radii, RoundedRect},
        scene::{Draw, Id},
    };

    let pane = placed(60.0, 12.0, 1.0);
    let fallback = [0.1, 0.12, 0.15, 1.0];
    let tint = [0.2, 0.2, 0.2, 0.25];
    let mut matched = vec![
        RoundedRect::new(
            Id::default(),
            pane.rect.to_logical(Scale::from(1.0)),
            tint,
            Radii::all(12.0),
            1.0,
        )
        .element(Scale::from(1.0)),
        OutputElement::new(
            Id::default(),
            pane.rect.to_i32_round(),
            Draw::Solid([0.0; 4]),
        ),
    ];
    let fused = fuse_glass_fallback(&mut matched, Some(1), &pane, None, fallback);
    assert!((fused[0] - (tint[0] + fallback[0] * 0.75)).abs() < 1e-5);
    assert!((fused[3] - 1.0).abs() < 1e-5);
    assert_eq!(matched[0].geometry.size, (0, 0).into());
    assert_eq!(matched[0].alpha, 0.0);

    let mut unmatched = vec![
        OutputElement::new(
            Id::default(),
            Rectangle::new((0, 0).into(), (20, 20).into()),
            Draw::Solid([0.5, 0.5, 0.5, 0.5]),
        ),
        OutputElement::new(
            Id::default(),
            pane.rect.to_i32_round(),
            Draw::Solid([0.0; 4]),
        ),
    ];
    let plain = fuse_glass_fallback(&mut unmatched, Some(1), &pane, None, fallback);
    assert_eq!(plain, fallback);
    assert_eq!(unmatched[0].geometry.size, (20, 20).into());
}
