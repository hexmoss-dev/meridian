use drm_fourcc::DrmFourcc;
use meridian_vulkan::Region;

use super::*;
use crate::{
    glass::{
        backdrop::Backdrop,
        blur_unit,
        pane::{Contrast, Pane, Placed},
        reach,
    },
    gpu::testing::Gpu,
    scene::{Draw, Element, Id},
};

fn read_halves_rect(gpu: &mut Gpu, tex: &Texture, rect: Rect) -> Vec<[f32; 4]> {
    gpu.renderer
        .read_halves(
            tex,
            Region {
                x: rect.loc.x.cast_unsigned(),
                y: rect.loc.y.cast_unsigned(),
                width: rect.size.w.cast_unsigned(),
                height: rect.size.h.cast_unsigned(),
            },
        )
        .and_then(|rb| rb.halves())
        .expect("read fp16 rect")
}

fn linear_to_srgb_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8
}

#[test]
fn packing_respects_threshold_pad_alignment_and_disjoint_slots() {
    assert!(!can_batch(0, (3, 1.0)));
    assert!(!can_batch(1, (3, 1.0)));
    assert!(!can_batch(2, (3, 1.0)));
    assert!(can_batch(3, (3, 1.0)));
    assert!(can_batch(3, (0, 2.5)));
    assert!(can_batch(3, (0, 7.0)));
    assert!(!can_batch(3, (0, 0.0)));
    assert!(!can_batch(MAX_ATLAS_REGIONS + 1, (3, 1.0)));

    let regions = [
        Rect::new((10, 20).into(), (192, 96).into()),
        Rect::new((300, 40).into(), (256, 128).into()),
        Rect::new((700, 100).into(), (128, 64).into()),
        Rect::new((900, 220).into(), (160, 112).into()),
    ];
    for blur in [(2, 1.0_f32), (3, 0.656), (4, 1.0), (0, 7.0), (0, 2.5)] {
        let unit = blur_unit(blur.0, blur.1);
        let min_pad = reach(blur.0, blur.1) + 2;
        let layout = pack_regions(&regions, blur).expect("regions pack");
        assert!(layout.pad >= min_pad);
        assert_eq!(layout.pad % unit, 0);
        assert_eq!(layout.used_size.w % unit, 0);
        assert_eq!(layout.used_size.h % unit, 0);
        assert_eq!(layout.texture_size.w % unit, 0);
        assert_eq!(layout.texture_size.h % unit, 0);
        assert!(layout.texture_size.w <= MAX_ATLAS_DIM);
        assert!(layout.texture_size.h <= MAX_ATLAS_DIM);
        assert_eq!(layout.slots.len(), regions.len());
        let used_bounds = Rect::from_size(layout.used_size);
        for (idx, slot) in layout.slots.iter().enumerate() {
            assert_eq!(slot.output_area, regions[idx]);
            assert!(used_bounds.contains_rect(slot.padded));
            assert_eq!(slot.padded.loc.x % unit, 0);
            assert_eq!(slot.padded.loc.y % unit, 0);
            assert_eq!(slot.content.loc.x % unit, 0);
            assert_eq!(slot.content.loc.y % unit, 0);
            assert!(slot.content.loc.x - slot.padded.loc.x >= min_pad);
            assert!(slot.content.loc.y - slot.padded.loc.y >= min_pad);
            assert!(
                (slot.padded.loc.x + slot.padded.size.w)
                    - (slot.content.loc.x + slot.content.size.w)
                    >= min_pad
            );
            assert!(
                (slot.padded.loc.y + slot.padded.size.h)
                    - (slot.content.loc.y + slot.content.size.h)
                    >= min_pad
            );
            for other in &layout.slots[idx + 1..] {
                assert!(
                    !slot.padded.overlaps(other.padded),
                    "padded slots overlapped: {:?} vs {:?}",
                    slot.padded,
                    other.padded
                );
            }
            let uv = slot_uv_bounds(slot.content, layout.texture_size);
            assert!(uv[0] > 0.0 && uv[1] > 0.0 && uv[2] < 1.0 && uv[3] < 1.0);
            assert!(uv[0] <= uv[2] && uv[1] <= uv[3]);
        }
    }

    let one = slot_uv_bounds(
        Rect::new((3, 5).into(), (1, 1).into()),
        Size::from((16, 16)),
    );
    assert!((one[0] - one[2]).abs() < 1e-6);
    assert!((one[1] - one[3]).abs() < 1e-6);
}

#[test]
fn packing_rejects_oversized_regions_and_total_pixel_cap() {
    let huge = [
        Rect::new((0, 0).into(), (MAX_ATLAS_DIM + 1, 64).into()),
        Rect::new((0, 100).into(), (64, 64).into()),
        Rect::new((0, 200).into(), (64, 64).into()),
    ];
    assert_eq!(pack_regions(&huge, (3, 1.0)), None);

    let wide = [
        Rect::new((0, 0).into(), (3000, 1200).into()),
        Rect::new((0, 0).into(), (3000, 1200).into()),
        Rect::new((0, 0).into(), (3000, 1200).into()),
    ];
    assert_eq!(pack_regions(&wide, (3, 1.0)), None);

    let empty = [Rect::new((0, 0).into(), (0, 64).into())];
    assert_eq!(pack_regions(&empty, (3, 1.0)), None);
    assert_eq!(pack_regions(&[], (3, 1.0)), None);
}

fn assert_pane_matches_standalone(
    gpu: &mut Gpu,
    atlas: &BlurAtlas,
    standalone: &Backdrop,
    slot: PackedSlot,
    blur: (u32, f32),
    idx: usize,
) {
    let area = slot.output_area;
    let output_size = Size::from((700, 160));
    let placed = Placed {
        rect: area.to_f64(),
        radii: [12.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let make_pane = |tex: &Texture, hist: &Rc<History>, pane_area: Rect| {
        Pane {
            id: Id::new(),
            inside_id: Id::new(),
            blur: tex.clone(),
            history: hist.clone(),
            area: pane_area,
            shape: placed,
            contrast: Contrast::None,
            clarity: 0.5,
            refraction: 0.0,
            thickness: 1.0,
            white: 1.0,
            rimmed: false,
            lens: false,
            clip: None,
            normalize_alpha: false,
            behind: None,
            tint: [0.0; 4],
        }
        .elements()
    };
    let atlas_out = gpu::texture(&mut gpu.renderer, "atlas-out", (700, 160)).expect("tex");
    scene::draw_into(
        &mut gpu.renderer,
        &atlas_out,
        make_pane(atlas.blurred(), atlas.history(), slot.virtual_area),
        output_size,
        Transform::Normal,
        [0.0; 4],
    )
    .expect("draw atlas pane");
    let alone_out = gpu::texture(&mut gpu.renderer, "alone-out", (700, 160)).expect("tex");
    scene::draw_into(
        &mut gpu.renderer,
        &alone_out,
        make_pane(standalone.blurred(), &standalone.history, standalone.area),
        output_size,
        Transform::Normal,
        [0.0; 4],
    )
    .expect("draw standalone pane");
    let read_region = Region {
        x: area.loc.x.cast_unsigned(),
        y: area.loc.y.cast_unsigned(),
        width: area.size.w.cast_unsigned(),
        height: area.size.h.cast_unsigned(),
    };
    let atlas_rgba = gpu
        .renderer
        .read(&atlas_out, read_region)
        .and_then(|rb| rb.rgba())
        .expect("read atlas pane");
    let alone_rgba = gpu
        .renderer
        .read(&alone_out, read_region)
        .and_then(|rb| rb.rgba())
        .expect("read alone pane");
    let pane_diff = atlas_rgba
        .iter()
        .zip(&alone_rgba)
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        pane_diff <= 1,
        "blur {blur:?} slot {idx} rendered Pane differed by {pane_diff}/255"
    );
}

fn assert_slot_matches_standalone(
    gpu: &mut Gpu,
    atlas: &BlurAtlas,
    slot: PackedSlot,
    below: &[OutputElement],
    blur: (u32, f32),
    idx: usize,
) {
    let area = slot.output_area;
    let shift = AtlasMode::from_blur(blur).expect("mode").final_shift();
    let (bw, bh) = atlas.blurred().size();
    let blurred_size = Size::from((bw.cast_signed(), bh.cast_signed()));
    let mut standalone = Backdrop::new(&mut gpu.renderer, area, blur).expect("standalone");
    standalone
        .update(&mut gpu.renderer, below, area, [0.0; 4])
        .expect("standalone update");
    let slot_blurred = slot_rect_at_level(slot.content, shift);
    let (sw, sh) = standalone.blurred().size();
    assert_eq!(
        (
            slot_blurred.size.w.cast_unsigned(),
            slot_blurred.size.h.cast_unsigned()
        ),
        (sw, sh),
        "blur {blur:?} slot {idx} dimensions diverged"
    );
    let atlas_px = read_halves_rect(gpu, atlas.blurred(), slot_blurred);
    let alone_px = read_halves_rect(
        gpu,
        standalone.blurred(),
        Rect::from_size((sw.cast_signed(), sh.cast_signed()).into()),
    );
    let mut max_diff = 0_u8;
    for (a, b) in atlas_px.iter().zip(&alone_px) {
        for ch in 0..4 {
            let diff = linear_to_srgb_u8(a[ch]).abs_diff(linear_to_srgb_u8(b[ch]));
            max_diff = max_diff.max(diff);
        }
    }
    assert!(
        max_diff <= 1,
        "blur {blur:?} slot {idx} differed from standalone Backdrop by {max_diff}/255"
    );
    if idx == 1 {
        for px in &atlas_px {
            assert!(
                px[0] < 1e-4 && px[2] < 1e-4 && px[1] > 0.99,
                "blur {blur:?} pure green slot had cross-cluster bleed: {px:?}"
            );
        }
    }
    if idx == 2 {
        for px in &atlas_px {
            assert!(
                px[0] < 1e-4 && px[1] < 1e-4 && px[2] > 0.99,
                "blur {blur:?} pure blue slot had cross-cluster bleed: {px:?}"
            );
        }
    }
    let left_guard = Rect::new(
        (slot_blurred.loc.x - 1, slot_blurred.loc.y).into(),
        (1, slot_blurred.size.h).into(),
    );
    assert!(Rect::from_size(blurred_size).contains_rect(left_guard));
    let guard_col = read_halves_rect(gpu, atlas.blurred(), left_guard);
    let stride = slot_blurred.size.w as usize;
    for (row, guard) in guard_col.iter().enumerate() {
        let border = atlas_px[row * stride];
        for ch in 0..4 {
            assert!(
                (guard[ch] - border[ch]).abs() < 1e-3,
                "blur {blur:?} slot {idx} row {row} ch {ch}: guard {guard:?} != border {border:?}"
            );
        }
    }
    assert_pane_matches_standalone(gpu, atlas, &standalone, slot, blur, idx);
}

#[test]
fn packed_contrasting_clusters_match_standalone_backdrop_with_zero_bleed() {
    let mut gpu = Gpu::any().expect("a GPU");
    let regions = [
        Rect::new((32, 32).into(), (128, 96).into()),
        Rect::new((200, 32).into(), (128, 96).into()),
        Rect::new((368, 32).into(), (128, 96).into()),
        Rect::new((536, 32).into(), (128, 96).into()),
    ];
    let scene_0 = vec![
        Element::new(
            Id::new(),
            Rect::new((76, 32).into(), (24, 96).into()),
            Draw::Solid([1.0, 1.0, 1.0, 1.0]),
        ),
        Element::new(Id::new(), regions[0], Draw::Solid([1.0, 0.0, 0.0, 1.0])),
    ];
    let scene_1 = vec![Element::new(
        Id::new(),
        regions[1],
        Draw::Solid([0.0, 1.0, 0.0, 1.0]),
    )];
    let scene_2 = vec![Element::new(
        Id::new(),
        regions[2],
        Draw::Solid([0.0, 0.0, 1.0, 1.0]),
    )];
    let scene_3 = vec![
        Element::new(
            Id::new(),
            Rect::new((536, 32).into(), (64, 48).into()),
            Draw::Solid([0.05, 0.05, 0.05, 1.0]),
        ),
        Element::new(
            Id::new(),
            Rect::new((600, 80).into(), (64, 48).into()),
            Draw::Solid([0.05, 0.05, 0.05, 1.0]),
        ),
        Element::new(Id::new(), regions[3], Draw::Solid([1.0, 1.0, 0.0, 1.0])),
    ];
    let scenes: [&[OutputElement]; 4] = [&scene_0, &scene_1, &scene_2, &scene_3];

    for blur in [(2, 1.0_f32), (3, 0.656), (4, 1.0), (0, 7.0), (0, 2.5)] {
        let layout = pack_regions(&regions, blur).expect("layout packs");
        let mut atlas = BlurAtlas::new(
            &mut gpu.renderer,
            layout.texture_size,
            blur,
            DrmFourcc::Abgr8888,
        )
        .expect("atlas");
        let inputs: Vec<AtlasRegion<'_>> = regions
            .iter()
            .zip(scenes)
            .map(|(&area, below)| AtlasRegion {
                area,
                below,
                clear: [0.0; 4],
            })
            .collect();
        let slots = atlas
            .blur_regions(&mut gpu.renderer, &inputs, &layout, blur)
            .expect("atlas blur");
        for (idx, (&slot, below)) in slots.iter().zip(scenes).enumerate() {
            assert_slot_matches_standalone(&mut gpu, &atlas, slot, below, blur, idx);
        }
    }
}

#[test]
fn atlas_reuses_textures_across_frames_and_supports_fp16() {
    let mut gpu = Gpu::any().expect("a GPU");
    let regions = [
        Rect::new((0, 0).into(), (96, 64).into()),
        Rect::new((120, 0).into(), (96, 64).into()),
        Rect::new((240, 0).into(), (96, 64).into()),
    ];
    let blur = (3, 1.0_f32);
    let layout = pack_regions(&regions, blur).expect("layout");
    let mut atlas = BlurAtlas::new(
        &mut gpu.renderer,
        layout.texture_size,
        blur,
        DrmFourcc::Abgr16161616f,
    )
    .expect("fp16 atlas");
    assert_eq!(atlas.fourcc(), DrmFourcc::Abgr16161616f);
    assert!(atlas.can_reuse(&gpu.renderer, &layout, blur, DrmFourcc::Abgr16161616f));
    assert!(!atlas.can_reuse(&gpu.renderer, &layout, blur, DrmFourcc::Abgr8888));
    assert!(!atlas.can_reuse(&gpu.renderer, &layout, (4, 1.0), DrmFourcc::Abgr16161616f));

    let fine = 0.002_f32;
    let els: Vec<Vec<OutputElement>> = regions
        .iter()
        .map(|&r| {
            vec![Element::new(
                Id::new(),
                r,
                Draw::Solid([fine, fine, fine, 1.0]),
            )]
        })
        .collect();
    let inputs: Vec<AtlasRegion<'_>> = regions
        .iter()
        .zip(&els)
        .map(|(&area, below)| AtlasRegion {
            area,
            below,
            clear: [0.0; 4],
        })
        .collect();
    let behind_before = atlas.behind().0.clone();
    let blurred_before = atlas.blurred().clone();
    let slots = atlas
        .blur_regions(&mut gpu.renderer, &inputs, &layout, blur)
        .expect("first pass");
    assert_eq!(atlas.generation(), 1);
    assert_eq!(atlas.history().count(), 1);
    let sample = read_halves_rect(
        &mut gpu,
        atlas.behind().0,
        Rect::new(
            (slots[0].content.loc.x + 16, slots[0].content.loc.y + 16).into(),
            (1, 1).into(),
        ),
    )[0];
    assert!(
        (sample[0] - fine).abs() < 0.0005,
        "FP16 atlas behind quantized {fine}: got {sample:?}"
    );

    atlas
        .blur_regions(&mut gpu.renderer, &inputs, &layout, blur)
        .expect("second pass");
    assert_eq!(atlas.generation(), 2);
    assert_eq!(atlas.history().count(), 2);
    assert!(atlas.behind().0.same(&behind_before));
    assert!(atlas.blurred().same(&blurred_before));
    assert!(
        atlas
            .blur_regions(&mut gpu.renderer, &inputs, &layout, (0, 2.5))
            .is_err(),
        "mismatched blur mode must be rejected with VulkanError::Misuse"
    );
}
