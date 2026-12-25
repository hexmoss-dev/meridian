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
