use super::*;

fn at(x: i32) -> Rectangle<i32, Physical> {
    Rectangle::new((x, 0).into(), (100, 100).into())
}

fn frames(
    promotions: &mut Promotions,
    fit: &[(Id, Rectangle<i32, Physical>)],
    on: &[Id],
    count: u32,
) -> Vec<Id> {
    let mut promoted = Vec::new();
    for _ in 0..count {
        promoted = promotions.frame(fit, on);
    }
    promoted
}

#[test]
fn a_window_goes_on_a_plane_once_it_stayed_put() {
    let mut promotions = Promotions::default();
    let video = Id::new();
    assert_eq!(
        frames(&mut promotions, &[(video, at(0))], &[], STABLE_FRAMES - 1),
        []
    );
    assert!(
        promotions.frame(&[(video, at(5))], &[]).is_empty(),
        "moved, it starts again"
    );
    assert_eq!(
        frames(&mut promotions, &[(video, at(5))], &[], STABLE_FRAMES - 2),
        []
    );
    assert_eq!(promotions.frame(&[(video, at(5))], &[]), [video]);
    assert_eq!(
        promotions.frame(&[(video, at(9))], &[video]),
        [video],
        "on a plane, it moves there"
    );
}

#[test]
fn a_window_that_came_off_waits_longer_each_time() {
    let mut promotions = Promotions::default();
    let video = Id::new();
    let fit = [(video, at(0))];
    assert_eq!(frames(&mut promotions, &fit, &[], STABLE_FRAMES), [video]);
    promotions.frame(&[], &[video]);
    assert_eq!(
        frames(&mut promotions, &fit, &[], STABLE_FRAMES * 2 - 1),
        []
    );
    assert_eq!(promotions.frame(&fit, &[]), [video]);
    promotions.frame(&[], &[video]);
    assert_eq!(
        frames(&mut promotions, &fit, &[], STABLE_FRAMES * 4 - 1),
        []
    );
    assert_eq!(promotions.frame(&fit, &[]), [video]);
}

#[test]
fn a_window_the_card_refused_waits_the_longest() {
    let mut promotions = Promotions::default();
    let video = Id::new();
    let fit = [(video, at(0))];
    frames(&mut promotions, &fit, &[], STABLE_FRAMES);
    promotions.refused(video);
    assert_eq!(frames(&mut promotions, &fit, &[], MAX_FRAMES - 1), []);
    assert_eq!(promotions.frame(&fit, &[]), [video]);
}

#[test]
fn a_window_long_unfit_is_forgotten() {
    let mut promotions = Promotions::default();
    let video = Id::new();
    let fit = [(video, at(0))];
    frames(&mut promotions, &fit, &[], STABLE_FRAMES);
    promotions.frame(&[], &[video]);
    frames(&mut promotions, &[], &[], REMEMBERED_FRAMES);
    assert_eq!(
        frames(&mut promotions, &fit, &[], STABLE_FRAMES),
        [video],
        "back to the first wait"
    );
}

#[test]
fn choose_zpos_accepts_mutable_zero_overlays_and_rejects_immutable_zero() {
    let mutable_zero = Zpos {
        value: 0,
        mutable: true,
        range: Some((0, 255)),
    };
    assert_eq!(
        choose_zpos(mutable_zero, mutable_zero, Some(mutable_zero), 0),
        Some(AssignedZpos::Set(1))
    );
    assert_eq!(
        choose_zpos(mutable_zero, mutable_zero, Some(mutable_zero), 2),
        Some(AssignedZpos::Set(3))
    );

    let immutable_zero = Zpos {
        value: 0,
        mutable: false,
        range: Some((0, 0)),
    };
    let immutable_one = Zpos {
        value: 1,
        mutable: false,
        range: Some((1, 1)),
    };
    let immutable_two = Zpos {
        value: 2,
        mutable: false,
        range: Some((2, 2)),
    };
    assert_eq!(choose_zpos(immutable_zero, immutable_zero, None, 0), None);
    assert_eq!(
        choose_zpos(immutable_one, immutable_zero, Some(immutable_two), 0),
        Some(AssignedZpos::Inherited)
    );
    assert_eq!(
        choose_zpos(mutable_zero, immutable_zero, Some(immutable_one), 0),
        None
    );
}

#[test]
fn choose_zpos_rejects_immutable_overlay_at_or_above_mutable_cursor_max() {
    let primary = Zpos {
        value: 0,
        mutable: false,
        range: Some((0, 0)),
    };
    let overlay = Zpos {
        value: 5,
        mutable: false,
        range: Some((5, 5)),
    };
    let cursor_at_overlay = Zpos {
        value: 0,
        mutable: true,
        range: Some((0, 5)),
    };
    let cursor_below_overlay = Zpos {
        value: 0,
        mutable: true,
        range: Some((0, 3)),
    };
    let cursor_without_range = Zpos {
        value: 0,
        mutable: true,
        range: None,
    };
    let cursor_above_overlay = Zpos {
        value: 0,
        mutable: true,
        range: Some((0, 6)),
    };
    assert_eq!(
        choose_zpos(overlay, primary, Some(cursor_at_overlay), 0),
        None
    );
    assert_eq!(
        choose_zpos(overlay, primary, Some(cursor_below_overlay), 0),
        None
    );
    assert_eq!(
        choose_zpos(overlay, primary, Some(cursor_without_range), 0),
        None
    );
    assert_eq!(
        choose_zpos(overlay, primary, Some(cursor_above_overlay), 0),
        Some(AssignedZpos::Inherited)
    );
}

#[test]
fn forget_queued_resets_committed_state_so_retry_reemits_overlay_properties() {
    use meridian_kms::{
        Props,
        drm::control::{PlaneType, from_u32},
    };

    let plane = Plane {
        handle: from_u32(1).expect("plane handle"),
        kind: PlaneType::Overlay,
        possible_crtcs: 1,
        crtc: None,
        framebuffer: None,
        formats: Vec::new(),
        async_formats: None,
        props: Props::default(),
    };
    let mut overlay = Overlay::new(plane, AssignedZpos::Inherited);
    overlay.wanted = None;
    overlay.queued_now();
    assert!(!overlay.changed());
    assert!(overlay.is_off());

    overlay.forget_queued();
    assert!(overlay.changed());
    assert!(!overlay.is_off());
}

#[test]
fn overlay_layout_comparison_includes_yuv_color_encoding() {
    use meridian_vulkan::{Encoding, Matrix};

    let format = Format {
        fourcc: u32::from_le_bytes(*b"NV12"),
        modifier: 0,
    };
    let src = [0, 0, 1920 << 16, 1080 << 16];
    let dst = Rectangle::from_size((1920, 1080).into());
    let bt601 = Encoding {
        matrix: Matrix::Bt601,
        full_range: false,
    };
    let bt709 = Encoding {
        matrix: Matrix::Bt709,
        full_range: false,
    };
    let bt709_full = Encoding {
        matrix: Matrix::Bt709,
        full_range: true,
    };
    assert!(plane_layout_matches(
        (format, src, dst, bt709),
        (format, src, dst, bt709)
    ));
    assert!(!plane_layout_matches(
        (format, src, dst, bt601),
        (format, src, dst, bt709)
    ));
    assert!(!plane_layout_matches(
        (format, src, dst, bt709),
        (format, src, dst, bt709_full)
    ));
}
