use std::os::unix::fs::MetadataExt;

use super::*;

#[test]
fn the_renderers_own_descriptors_of_its_node_are_found() {
    let Some(node) = crate::backend::gpu::test_node() else {
        return;
    };
    let rdev = std::fs::metadata(&node).expect("the node stats").rdev();
    let before = open_on(rdev).expect("the descriptors read");
    let renderer = crate::renderer::open(Some(rdev), false).expect("Vulkan on the node");
    let after = open_on(rdev).expect("the descriptors read");
    assert!(
        after.iter().any(|fd| !before.contains(fd)),
        "the renderer opened the node itself: {before:?} then {after:?}"
    );
    drop(renderer);
}
