use super::*;
use crate::{
    gpu::testing::Gpu,
    scene::{Draw, Element, Id},
};

#[test]
fn changes_outside_within_do_not_redraw_or_reblur_backdrop() {
    let mut gpu = Gpu::any().expect("a GPU");
    let area = Rectangle::new((0, 0).into(), (128, 128).into());
    let needed = Rectangle::new((0, 0).into(), (128, 64).into());
    let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (2, 1.0)).expect("backdrop");
    let bg = Element::new(Id::new(), area, Draw::Solid([0.1, 0.2, 0.3, 1.0]));
    let window_id = Id::new();
    let win_a = Element::new(
        window_id,
        Rectangle::new((0, 80).into(), (128, 48).into()),
        Draw::Solid([1.0, 0.0, 0.0, 1.0]),
    );
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[win_a, bg.clone()], needed, [0.0; 4])
            .expect("first update")
    );

    // Window changes inside unused SLACK margin (y=80..128, outside needed y=0..64).
    let win_b = Element::new(
        window_id,
        Rectangle::new((0, 80).into(), (128, 48).into()),
        Draw::Solid([0.0, 1.0, 0.0, 1.0]),
    );
    assert!(
        !backdrop
            .update(
                &mut gpu.renderer,
                &[win_b.clone(), bg.clone()],
                needed,
                [0.0; 4]
            )
            .expect("slack-only change skipped")
    );

    // Once needed expands to cover y=0..96, the backdrop updates for the newly exposed strip.
    let grown = Rectangle::new((0, 0).into(), (128, 96).into());
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[win_b, bg], grown, [0.0; 4])
            .expect("growth into slack updates")
    );
}

#[test]
fn fp16_backdrop_allocates_half_float_and_preserves_sub_8bit_steps() {
    let mut gpu = Gpu::any().expect("a GPU");
    let area = Rectangle::new((0, 0).into(), (32, 32).into());
    let mut backdrop =
        Backdrop::with_format(&mut gpu.renderer, area, (1, 1.0), DrmFourcc::Abgr16161616f)
            .expect("FP16 backdrop");
    assert_eq!(
        backdrop.behind().0.format().fourcc,
        DrmFourcc::Abgr16161616f as u32
    );
    let fine = 0.002_f32;
    let bg = Element::new(Id::new(), area, Draw::Solid([fine, fine, fine, 1.0]));
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[bg], area, [0.0; 4])
            .expect("FP16 update")
    );
    let pixel = gpu
        .renderer
        .read_halves(
            backdrop.behind().0,
            meridian_vulkan::Region {
                x: 16,
                y: 16,
                width: 1,
                height: 1,
            },
        )
        .expect("readback")
        .halves()
        .expect("halves")[0];
    assert!(
        (pixel[0] - fine).abs() < 0.0005,
        "FP16 backdrop quantized sub-8-bit value {fine}: got {pixel:?}"
    );
}

#[test]
fn dual_kawase_reach_prevents_slack_clear_color_bleeding_into_glass() {
    let mut gpu = Gpu::any().expect("a GPU");
    let halvings = 4;
    let spread = 1.0_f32;
    let bounds = Rectangle::new((160, 160).into(), (64, 64).into());
    let needed = crate::glass::grown(bounds, crate::glass::reach(halvings, spread));
    let area = crate::glass::grown(needed, crate::glass::SLACK);
    let mut backdrop =
        Backdrop::new(&mut gpu.renderer, area, (halvings, spread)).expect("backdrop");
    let green = Element::new(Id::new(), area, Draw::Solid([0.0, 1.0, 0.0, 1.0]));
    let magenta = [1.0, 0.0, 1.0, 1.0];
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[green], needed, magenta)
            .expect("update")
    );
    let blurred = backdrop.blurred();
    let (bw, bh) = blurred.size();
    // Sample the blurred edge right inside `bounds` (halved texture at halvings >= 4).
    let x = ((bounds.loc.x - area.loc.x) * bw.cast_signed() / area.size.w).cast_unsigned();
    let y = ((bounds.loc.y - area.loc.y) * bh.cast_signed() / area.size.h).cast_unsigned();
    let edge = gpu
        .renderer
        .read_halves(
            blurred,
            meridian_vulkan::Region {
                x,
                y,
                width: 1,
                height: 1,
            },
        )
        .expect("readback")
        .halves()
        .expect("halves")[0];
    assert!(
        edge[0] < 1e-3 && edge[2] < 1e-3,
        "clear color bled from slack border into glass edge: {edge:?}"
    );
}

#[test]
fn clear_backdrop_skips_blur_chain_and_preserves_sharp_pixels() {
    let mut gpu = Gpu::any().expect("a GPU");
    let area = Rectangle::new((0, 0).into(), (64, 32).into());
    let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (0, 0.0)).expect("clear");
    assert!(std::ptr::eq(backdrop.blurred(), backdrop.behind().0));
    assert!(std::ptr::eq(backdrop.smallest(), backdrop.behind().0));

    let left = Element::new(
        Id::new(),
        Rectangle::new((0, 0).into(), (32, 32).into()),
        Draw::Solid([1.0, 0.0, 0.0, 1.0]),
    );
    let right = Element::new(
        Id::new(),
        Rectangle::new((32, 0).into(), (32, 32).into()),
        Draw::Solid([0.0, 0.0, 1.0, 1.0]),
    );
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[left, right], area, [0.0; 4])
            .expect("clear update")
    );
    let seam = gpu
        .renderer
        .read(
            backdrop.blurred(),
            meridian_vulkan::Region {
                x: 31,
                y: 16,
                width: 2,
                height: 1,
            },
        )
        .and_then(|readback| readback.rgba())
        .expect("readback");
    assert!(
        seam[0] > 240 && seam[2] < 15,
        "left pixel blurred across seam: {:?}",
        &seam[0..4]
    );
    assert!(
        seam[4] < 15 && seam[6] > 240,
        "right pixel blurred across seam: {:?}",
        &seam[4..8]
    );
}

#[test]
fn shift_by_preserves_backdrop_and_skips_reblur_on_rigid_translation() {
    let mut gpu = Gpu::any().expect("a GPU");
    let area = Rectangle::new((100, 80).into(), (128, 64).into());
    let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (2, 1.0)).expect("backdrop");
    let id = Id::new();
    let make = |dx: i32, dy: i32| {
        vec![Element::new(
            id,
            Rectangle::new((100 + dx, 80 + dy).into(), (128, 64).into()),
            Draw::Solid([0.2, 0.4, 0.6, 1.0]),
        )]
    };
    assert!(
        backdrop
            .update(&mut gpu.renderer, &make(0, 0), area, [0.0; 4])
            .expect("initial update")
    );
    let delta = Point::from((37, -19));
    backdrop.shift_by(delta);
    let shifted_area = Rectangle::new((137, 61).into(), (128, 64).into());
    assert_eq!(backdrop.area, shifted_area);
    assert!(
        !backdrop
            .update(&mut gpu.renderer, &make(37, -19), shifted_area, [0.0; 4])
            .expect("rigid shift update"),
        "rigidly translated elements must not re-draw or re-blur after shift_by"
    );
}

#[test]
fn oversized_backdrop_clips_initial_draw_to_within_and_clears_growth_cleanly() {
    let mut gpu = Gpu::any().expect("a GPU");
    let area = Rectangle::new((0, 0).into(), (256, 256).into());
    let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (2, 1.0)).expect("backdrop");
    // Pre-fill the full texture with bright magenta before moving it.
    let magenta = Element::new(Id::new(), area, Draw::Solid([1.0, 0.0, 1.0, 1.0]));
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[magenta], area, [0.0; 4])
            .expect("seed magenta")
    );

    // Move and redraw only a small 128x128 sub-region inside the 256x256 backdrop.
    backdrop.move_to(area);
    let small = Rectangle::new((0, 0).into(), (128, 128).into());
    let green = Element::new(Id::new(), area, Draw::Solid([0.0, 1.0, 0.0, 1.0]));
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[green], small, [0.0; 4])
            .expect("small update after move_to")
    );
    // Pixels outside `small` must not have been cleared/redrawn during the small pass.
    let untouched = gpu
        .renderer
        .read(
            backdrop.behind().0,
            meridian_vulkan::Region {
                x: 200,
                y: 200,
                width: 1,
                height: 1,
            },
        )
        .and_then(|rb| rb.rgba())
        .expect("read untouched");
    assert!(
        untouched[0] > 240 && untouched[2] > 240,
        "oversized backdrop initial pass should skip clearing/drawing outside within, got {untouched:?}"
    );
    // Inside `small` away from its blur-reach edge, old magenta must not bleed in.
    let blurred = backdrop.blurred();
    let (bw, bh) = blurred.size();
    let inner = gpu
        .renderer
        .read_halves(
            blurred,
            meridian_vulkan::Region {
                x: (40 * bw.cast_signed() / area.size.w).cast_unsigned(),
                y: (40 * bh.cast_signed() / area.size.h).cast_unsigned(),
                width: 1,
                height: 1,
            },
        )
        .expect("read inner")
        .halves()
        .expect("halves")[0];
    assert!(
        inner[0] < 1e-3 && inner[1] > 0.9 && inner[2] < 1e-3,
        "old pixels outside within bled into inner glass region: {inner:?}"
    );

    let grown = Rectangle::new((0, 0).into(), (224, 224).into());
    let small_green = Element::new(Id::new(), small, Draw::Solid([0.0, 1.0, 0.0, 1.0]));
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[small_green], grown, [0.0; 4])
            .expect("growth clears stale region")
    );
    let cleared = gpu
        .renderer
        .read(
            backdrop.behind().0,
            meridian_vulkan::Region {
                x: 200,
                y: 200,
                width: 1,
                height: 1,
            },
        )
        .and_then(|rb| rb.rgba())
        .expect("read cleared");
    assert_eq!(
        cleared,
        [0, 0, 0, 0],
        "growing within into previously skipped transparent area must clear stale pixels"
    );
}

#[test]
fn guard_band_clears_stale_pixels_at_within_edge_on_move_and_shrink() {
    let mut gpu = Gpu::any().expect("a GPU");
    let area = Rectangle::new((0, 0).into(), (256, 256).into());
    let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (2, 1.0)).expect("backdrop");
    let magenta = Element::new(Id::new(), area, Draw::Solid([1.0, 0.0, 1.0, 1.0]));
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[magenta], area, [0.0; 4])
            .expect("seed full magenta")
    );

    // Move and update only a 128x128 sub-region touching x=128 with green:
    // stale magenta just past x=128 must not bleed into blurred pixels at x=126.
    backdrop.move_to(area);
    let small = Rectangle::new((0, 0).into(), (128, 128).into());
    let green = Element::new(Id::new(), small, Draw::Solid([0.0, 1.0, 0.0, 1.0]));
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[green], small, [0.0; 4])
            .expect("small update after move_to")
    );
    let blurred = backdrop.blurred();
    let (bw, bh) = blurred.size();
    let edge_region = meridian_vulkan::Region {
        x: (126 * bw.cast_signed() / area.size.w).cast_unsigned(),
        y: (40 * bh.cast_signed() / area.size.h).cast_unsigned(),
        width: 1,
        height: 1,
    };
    let edge = gpu
        .renderer
        .read_halves(blurred, edge_region)
        .expect("read blurred edge")
        .halves()
        .expect("halves")[0];
    assert!(
        edge[0] < 1e-3 && edge[2] < 1e-3,
        "stale magenta outside within bled into blurred edge after move_to: {edge:?}"
    );

    // Draw full-area red, then shrink within to 128x128 with blue:
    // stale red outside 128x128 must be cleared in the guard band so x=126 has zero red bleed.
    let red = Element::new(Id::new(), area, Draw::Solid([1.0, 0.0, 0.0, 1.0]));
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[red], area, [0.0; 4])
            .expect("full red")
    );
    let blue = Element::new(Id::new(), small, Draw::Solid([0.0, 0.0, 1.0, 1.0]));
    assert!(
        backdrop
            .update(&mut gpu.renderer, &[blue], small, [0.0; 4])
            .expect("shrink to blue")
    );
    let shrunk_edge = gpu
        .renderer
        .read_halves(backdrop.blurred(), edge_region)
        .expect("read shrunk blurred edge")
        .halves()
        .expect("halves")[0];
    assert!(
        shrunk_edge[0] < 1e-3,
        "stale red outside within bled into blurred edge after shrink: {shrunk_edge:?}"
    );
}

#[test]
fn set_blur_updates_pyramid_and_gaussian_in_place_without_reallocating_behind() {
    let mut gpu = Gpu::any().expect("a GPU");
    let area = Rectangle::new((0, 0).into(), (128, 128).into());
    let bg = Element::new(Id::new(), area, Draw::Solid([0.2, 0.5, 0.8, 1.0]));

    let mut pyramid = Backdrop::new(&mut gpu.renderer, area, (3, 0.656)).expect("pyramid");
    assert!(
        pyramid
            .update(&mut gpu.renderer, std::slice::from_ref(&bg), area, [0.0; 4])
            .expect("initial pyramid")
    );
    let behind_before = pyramid.behind().0.clone();
    let behind_count_before = pyramid.behind().1.count();
    let blur_count_before = pyramid.history.count();
    assert!(
        pyramid
            .set_blur(&mut gpu.renderer, (4, 1.0))
            .expect("extend pyramid in place")
    );
    assert!(pyramid.behind().0.same(&behind_before));
    assert_eq!(pyramid.behind().1.count(), behind_count_before);
    assert!(pyramid.history.count() > blur_count_before);
    assert!(
        pyramid
            .set_blur(&mut gpu.renderer, (2, 0.7))
            .expect("shrink lod in place")
    );
    assert!(pyramid.behind().0.same(&behind_before));
    assert_eq!(pyramid.behind().1.count(), behind_count_before);
    assert!(
        pyramid
            .set_blur(&mut gpu.renderer, (0, 7.0))
            .expect("pyramid switches to half-res gaussian in place")
    );
    assert!(pyramid.behind().0.same(&behind_before));
    assert_eq!(pyramid.behind().1.count(), behind_count_before);
    assert!(
        pyramid
            .set_blur(&mut gpu.renderer, (3, 0.8))
            .expect("pyramid switches back from half-res gaussian in place")
    );
    assert!(pyramid.behind().0.same(&behind_before));
    assert_eq!(pyramid.behind().1.count(), behind_count_before);
    assert!(!pyramid.can_serve_blur((0, 2.0)));

    let mut gauss = Backdrop::new(&mut gpu.renderer, area, (0, 1.5)).expect("gaussian");
    assert!(
        gauss
            .update(&mut gpu.renderer, std::slice::from_ref(&bg), area, [0.0; 4])
            .expect("initial gaussian")
    );
    let g_behind = gauss.behind().0.clone();
    let g_count = gauss.history.count();
    assert!(
        gauss
            .set_blur(&mut gpu.renderer, (0, 3.0))
            .expect("update gaussian in place")
    );
    assert!(gauss.behind().0.same(&g_behind));
    assert!(gauss.history.count() > g_count);
    assert!(!gauss.can_serve_blur((0, 6.0)));

    let mut half_gauss = Backdrop::new(&mut gpu.renderer, area, (0, 6.0)).expect("half gaussian");
    assert!(
        half_gauss
            .update(&mut gpu.renderer, &[bg], area, [0.0; 4])
            .expect("initial half gaussian")
    );
    assert_eq!(half_gauss.blurred().size(), (64, 64));
    let hg_behind = half_gauss.behind().0.clone();
    let hg_count = half_gauss.history.count();
    assert!(
        half_gauss
            .set_blur(&mut gpu.renderer, (0, 9.0))
            .expect("update half gaussian in place")
    );
    assert!(half_gauss.behind().0.same(&hg_behind));
    assert!(half_gauss.history.count() > hg_count);
    assert!(!half_gauss.can_serve_blur((0, 3.0)));
    assert!(!half_gauss.can_serve_blur((3, 1.0)));
}

#[test]
fn backdrop_update_reuses_valid_pixels_across_within_shifts_and_invalidates_on_change() {
    let mut gpu = Gpu::any().expect("a GPU");
    let area = Rectangle::new((0, 0).into(), (256, 256).into());
    let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (3, 1.0)).expect("backdrop");
    let bg_id = Id::new();
    let stripe_id = Id::new();
    let static_below = vec![
        Element::new(
            stripe_id,
            Rectangle::new((40, 40).into(), (180, 120).into()),
            Draw::Solid([0.8, 0.2, 0.3, 1.0]),
        ),
        Element::new(bg_id, area, Draw::Solid([0.1, 0.2, 0.5, 1.0])),
    ];
    assert!(
        backdrop
            .update(&mut gpu.renderer, &static_below, area, [0.0; 4])
            .expect("initial full populate")
    );
    let rev_after_init = backdrop.history.count();

    for within in [
        Rectangle::new((16, 16).into(), (224, 224).into()),
        Rectangle::new((24, 20).into(), (200, 190).into()),
        Rectangle::new((32, 28).into(), (180, 160).into()),
        Rectangle::new((16, 16).into(), (224, 224).into()),
        area,
    ] {
        assert!(
            backdrop.is_unchanged(&static_below, within, [0.0; 4]),
            "is_unchanged must hold for sub-rect {within:?} inside full valid backdrop"
        );
        assert!(
            !backdrop
                .update(&mut gpu.renderer, &static_below, within, [0.0; 4])
                .expect("sub-rect reuse"),
            "shrinking or shifting within inside already-valid backdrop must not re-blur ({within:?})"
        );
        assert_eq!(backdrop.history.count(), rev_after_init);
    }

    // Mutating below inside within must immediately redraw and re-blur.
    let changed_below = vec![
        Element::new(
            stripe_id,
            Rectangle::new((40, 40).into(), (180, 120).into()),
            Draw::Solid([0.1, 0.9, 0.2, 1.0]),
        ),
        Element::new(bg_id, area, Draw::Solid([0.1, 0.2, 0.5, 1.0])),
    ];
    let sub = Rectangle::new((24, 20).into(), (200, 190).into());
    assert!(!backdrop.is_unchanged(&changed_below, sub, [0.0; 4]));
    assert!(
        backdrop
            .update(&mut gpu.renderer, &changed_below, sub, [0.0; 4])
            .expect("changed content updates")
    );
    assert!(backdrop.history.count() > rev_after_init);
}
