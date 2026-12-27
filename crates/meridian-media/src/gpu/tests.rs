use ash::vk;

use super::{
    dmabuf::{is_sampled_modifier_importable, select_import_disjoint},
    init_commands,
};

fn modifier_props(
    planes: u32,
    features: vk::FormatFeatureFlags2,
) -> vk::DrmFormatModifierProperties2EXT {
    vk::DrmFormatModifierProperties2EXT::default()
        .drm_format_modifier(1)
        .drm_format_modifier_plane_count(planes)
        .drm_format_modifier_tiling_features(features)
}

#[test]
fn sampled_modifier_filter_checks_plane_count_and_disjoint_support() {
    let sampled = vk::FormatFeatureFlags2::SAMPLED_IMAGE;
    let sampled_disjoint = sampled | vk::FormatFeatureFlags2::DISJOINT;

    assert!(!is_sampled_modifier_importable(
        &modifier_props(0, sampled),
        |_| true,
    ));
    assert!(!is_sampled_modifier_importable(
        &modifier_props(5, sampled_disjoint),
        |_| true,
    ));
    assert!(is_sampled_modifier_importable(
        &modifier_props(2, sampled_disjoint),
        |disjoint| disjoint,
    ));
    assert!(!is_sampled_modifier_importable(
        &modifier_props(2, sampled),
        |disjoint| disjoint,
    ));
    assert!(is_sampled_modifier_importable(
        &modifier_props(2, sampled),
        |disjoint| !disjoint,
    ));
    assert!(is_sampled_modifier_importable(
        &modifier_props(1, sampled),
        |disjoint| !disjoint,
    ));
}

#[test]
fn select_import_disjoint_handles_single_contiguous_and_disjoint_planes() {
    let sampled = vk::FormatFeatureFlags2::SAMPLED_IMAGE;
    let sampled_disjoint = sampled | vk::FormatFeatureFlags2::DISJOINT;

    assert!(!select_import_disjoint(1, true, sampled, true, false).expect("single plane"));
    assert!(!select_import_disjoint(2, true, sampled, true, false).expect("shared fd multi-plane"));
    assert!(
        select_import_disjoint(2, false, sampled_disjoint, true, true)
            .expect("separate fd multi-plane uses disjoint")
    );
    assert!(
        select_import_disjoint(2, true, sampled_disjoint, false, true)
            .expect("disjoint-only multi-plane uses disjoint")
    );
    assert!(
        select_import_disjoint(2, false, sampled, true, false).is_err(),
        "separate fd multi-plane without DISJOINT must be rejected"
    );
    assert!(
        select_import_disjoint(1, true, vk::FormatFeatureFlags2::empty(), true, true).is_err(),
        "missing SAMPLED_IMAGE must be rejected"
    );
}

#[test]
fn init_commands_destroys_pool_on_buffer_or_fence_error() {
    let mut destroyed = Vec::new();
    let buffer_err: Result<(u32, u32, u32), &str> = init_commands(
        || Ok(11),
        |_| Err("buffer failed"),
        || Ok(22),
        |pool| destroyed.push(pool),
    );
    assert_eq!(buffer_err, Err("buffer failed"));
    assert_eq!(destroyed, vec![11]);

    destroyed.clear();
    let fence_err: Result<(u32, u32, u32), &str> = init_commands(
        || Ok(17),
        |_| Ok(29),
        || Err("fence failed"),
        |pool| destroyed.push(pool),
    );
    assert_eq!(fence_err, Err("fence failed"));
    assert_eq!(destroyed, vec![17]);
}
