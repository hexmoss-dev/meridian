use super::*;

fn rect(x: i32, y: i32, width: u32, height: u32) -> vk::Rect2D {
    vk::Rect2D {
        offset: vk::Offset2D { x, y },
        extent: vk::Extent2D { width, height },
    }
}

#[test]
fn pass_area_picks_dont_care_for_covered_and_preserves_partial_gaps() {
    let size = (256, 128);
    let full = Region {
        x: 0,
        y: 0,
        width: 256,
        height: 128,
    };
    let sub = Region {
        x: 16,
        y: 24,
        width: 64,
        height: 32,
    };

    for target_undefined in [true, false] {
        let pass = pass_area(size, size, Some((full, true)), target_undefined);
        assert_eq!(pass.load, vk::AttachmentLoadOp::DONT_CARE);
        assert_eq!(pass.render_area, rect(0, 0, 256, 128));
        assert_eq!(pass.scissor, rect(0, 0, 256, 128));
    }

    let partial_reused = pass_area(size, size, Some((sub, true)), false);
    assert_eq!(partial_reused.load, vk::AttachmentLoadOp::DONT_CARE);
    assert_eq!(partial_reused.render_area, rect(16, 24, 64, 32));
    assert_eq!(partial_reused.scissor, rect(16, 24, 64, 32));

    let partial_fresh = pass_area(size, size, Some((sub, true)), true);
    assert_eq!(partial_fresh.load, vk::AttachmentLoadOp::CLEAR);
    assert_eq!(partial_fresh.render_area, rect(0, 0, 256, 128));
    assert_eq!(partial_fresh.scissor, rect(16, 24, 64, 32));

    let disjoint_reused = pass_area(size, size, Some((sub, false)), false);
    assert_eq!(disjoint_reused.load, vk::AttachmentLoadOp::LOAD);
    assert_eq!(disjoint_reused.render_area, rect(16, 24, 64, 32));

    let no_within_reused = pass_area(size, size, None, false);
    assert_eq!(no_within_reused.load, vk::AttachmentLoadOp::LOAD);
    let no_within_fresh = pass_area(size, size, None, true);
    assert_eq!(no_within_fresh.load, vk::AttachmentLoadOp::CLEAR);
}
