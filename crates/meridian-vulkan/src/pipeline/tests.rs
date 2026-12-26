use std::sync::atomic::Ordering;

use super::*;
use crate::Priority;

#[test]
fn pipelines_get_serves_repeated_and_alternating_keys_from_local_cache() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let pipelines = Pipelines::new(&device).expect("pipelines");
    let format = vk::Format::R8G8B8A8_UNORM;

    let solid = pipelines
        .get(Fragment::Solid, format, false, None)
        .expect("solid pipeline");
    let texture = pipelines
        .get(Fragment::Texture, format, true, None)
        .expect("texture pipeline");
    let lookups_after_warm = pipelines.made.lookups.load(Ordering::Relaxed);

    for _ in 0..8 {
        assert_eq!(
            pipelines
                .get(Fragment::Solid, format, false, None)
                .expect("solid hit"),
            solid
        );
        assert_eq!(
            pipelines
                .get(Fragment::Texture, format, true, None)
                .expect("texture hit"),
            texture
        );
    }

    assert_eq!(
        pipelines.made.lookups.load(Ordering::Relaxed),
        lookups_after_warm,
        "cached pipelines must resolve from the render-thread cache without relocking Made"
    );
    assert_eq!(device.validation_errors(), 0);
}
