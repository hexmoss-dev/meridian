use meridian_vulkan::Region;

use super::*;
use crate::gpu::testing::Gpu;

const ABGR: u32 = u32::from_le_bytes(*b"AB24");
const SIZE: (i32, i32) = (397, 261);

fn renderer() -> Gpu {
    Gpu::validated().expect("a renderer")
}

fn picture(renderer: &mut Renderer, lit: Option<Rect>) -> Texture {
    let (width, height) = SIZE;
    let mut bytes = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let white = lit.is_some_and(|lit| lit.contains((x, y)));
            let stripe = if (x / 7 + y / 5) % 2 == 0 { 230 } else { 20 };
            let [r, g, b] = if white {
                [255; 3]
            } else {
                [stripe, (x * 2) as u8, (y * 4) as u8]
            };
            bytes.extend([r, g, b, 255]);
        }
    }
    renderer
        .import_memory(
            &bytes,
            ABGR,
            (width as u32, height as u32),
            width as usize * 4,
            false,
        )
        .expect("the picture uploads")
}

fn pixels(renderer: &mut Renderer, tex: &Texture) -> Vec<u8> {
    let (width, height) = tex.size();
    let region = Region {
        x: 0,
        y: 0,
        width,
        height,
    };
    renderer
        .read(tex, region)
        .and_then(|readback| readback.rgba())
        .expect("the blur reads back")
}

fn light(renderer: &mut Renderer, tex: &Texture) -> (usize, usize, Vec<[f32; 4]>) {
    let (width, height) = tex.size();
    let region = Region {
        x: 0,
        y: 0,
        width,
        height,
    };
    let texels = renderer
        .read_halves(tex, region)
        .and_then(|readback| readback.halves())
        .expect("the blur reads back");
    (width as usize, height as usize, texels)
}

fn half_bits(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff).cast_signed() - 127 + 15;
    let mant = (bits >> 13) & 0x03ff;
    if exp <= 0 {
        sign
    } else if exp >= 31 {
        sign | 0x7c00
    } else {
        sign | ((exp as u16) << 10) | mant as u16
    }
}

#[test]
fn a_blur_again_where_the_picture_changed_matches_one_of_all_of_it() {
    let mut renderer = renderer();
    let whole = Rect::from_size(SIZE.into());
    let lits = [
        Rect::new((200, 120).into(), (5, 3).into()),
        Rect::new((0, 0).into(), (1, 1).into()),
        Rect::new((391, 258).into(), (6, 3).into()),
        Rect::new((180, 90).into(), (4, 4).into()),
        Rect::new((190, 110).into(), (6, 4).into()),
    ];
    for ((halvings, spread, whole_size), lit) in [
        (4, 1.0, true),
        (3, 0.7, false),
        (5, 1.0, true),
        (0, 1.5, true),
        (0, 7.0, false),
    ]
    .into_iter()
    .zip(lits)
    {
        let before = picture(&mut renderer, None);
        let after = picture(&mut renderer, Some(lit));
        let mut kept =
            Chain::new(&mut renderer, SIZE.into(), halvings, spread, whole_size).expect("a chain");
        kept.blur(&mut renderer, &before, &[whole]).expect("a blur");
        let changed = kept.blur(&mut renderer, &after, &[lit]).expect("a blur");
        let mut fresh =
            Chain::new(&mut renderer, SIZE.into(), halvings, spread, whole_size).expect("a chain");
        fresh.blur(&mut renderer, &after, &[whole]).expect("a blur");
        let width = kept.blurred().size().0.cast_signed();
        let (kept, fresh) = (
            pixels(&mut renderer, kept.blurred()),
            pixels(&mut renderer, fresh.blurred()),
        );
        for ((kept, fresh), at) in kept.chunks(4).zip(fresh.chunks(4)).zip(0..) {
            let apart = kept.iter().zip(fresh).map(|(k, f)| k.abs_diff(*f)).max();
            if apart == Some(0) {
                continue;
            }
            let point = (at % width, at / width);
            assert!(
                apart <= Some(1) && changed.iter().any(|rect| rect.contains(point)),
                "{halvings} halvings: {kept:?} kept at {point:?}, {fresh:?} anew, {changed:?} changed"
            );
        }
        assert!(
            changed.iter().all(|rect| rect.size.w < width),
            "{changed:?} spans the blur"
        );
    }
}

#[test]
fn a_blur_far_enough_ends_at_half_size_and_looks_as_one_at_whole_size() {
    let mut renderer = renderer();
    let whole = Rect::from_size(SIZE.into());
    let encoded = |light: f32| light.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0;
    for halvings in super::super::backdrop::HALVED_FROM..=6 {
        let stripes = picture(&mut renderer, None);
        let mut kept = Vec::new();
        for whole_size in [true, false] {
            let mut chain =
                Chain::new(&mut renderer, SIZE.into(), halvings, 1.0, whole_size).expect("a chain");
            chain
                .blur(&mut renderer, &stripes, &[whole])
                .expect("a blur");
            kept.push(light(&mut renderer, chain.blurred()));
        }
        let ((width, height, full), (half_width, half_height, half)) = (&kept[0], &kept[1]);
        assert_eq!((*width, *height), (397, 261));
        let at = |x: usize, size: usize, half: usize| {
            let place =
                ((x as f32 + 0.5) / size as f32 * half as f32 - 0.5).clamp(0.0, half as f32 - 1.0);
            let low = place.floor() as usize;
            (low, (low + 1).min(half - 1), place - low as f32)
        };
        for y in 0..*height {
            let (top, bottom, down) = at(y, *height, *half_height);
            for x in 0..*width {
                let (left, right, across) = at(x, *width, *half_width);
                for channel in 0..3 {
                    let texel = |x: usize, y: usize| half[y * half_width + x][channel];
                    let row = |y: usize| texel(left, y) * (1.0 - across) + texel(right, y) * across;
                    let up = row(top) * (1.0 - down) + row(bottom) * down;
                    let apart = (encoded(up) - encoded(full[y * width + x][channel])).abs();
                    assert!(
                        apart < 0.5,
                        "{halvings} halvings: {apart} of 255 apart at {x}, {y}"
                    );
                }
            }
        }
    }
}

#[test]
fn four_tap_blur_down_matches_nine_tap_tent_on_even_dimensions() {
    let mut renderer = renderer();
    let (width, height) = (128u32, 96u32);
    let mut halves_in = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let red = ((x * 7 + y * 3) % 256) as f32 / 255.0;
            let green = ((x * 13 + y * 5) % 256) as f32 / 255.0;
            let blue = ((x + y * 11) % 256) as f32 / 255.0;
            for v in [red, green, blue, 1.0_f32] {
                halves_in.extend_from_slice(&half_bits(v).to_le_bytes());
            }
        }
    }
    let src = renderer
        .import_memory(
            &halves_in,
            DrmFourcc::Abgr16161616f as u32,
            (width, height),
            width as usize * 8,
            false,
        )
        .expect("upload fp16");
    let fast_dst = gpu::texture_of(
        &mut renderer,
        "fast_down",
        DrmFourcc::Abgr16161616f,
        (64, 48),
    )
    .expect("fast dst");
    let tent_dst = gpu::texture_of(
        &mut renderer,
        "tent_down",
        DrmFourcc::Abgr16161616f,
        (64, 48),
    )
    .expect("tent dst");
    let whole = Rect::from_size((64, 48).into());
    pass_blur(
        &mut renderer,
        &blur_down::SHADER,
        &src,
        &fast_dst,
        -1.0,
        &[whole],
    )
    .expect("4-tap pass");
    pass_blur(
        &mut renderer,
        &blur_down::SHADER,
        &src,
        &tent_dst,
        1.0,
        &[whole],
    )
    .expect("9-tap pass");
    let (_, _, fast) = light(&mut renderer, &fast_dst);
    let (_, _, tent) = light(&mut renderer, &tent_dst);
    let max_diff = fast
        .iter()
        .zip(&tent)
        .flat_map(|(a, b)| a.iter().zip(b).map(|(x, y)| (x - y).abs()))
        .fold(0.0_f32, f32::max);
    assert!(
        max_diff < 1e-3,
        "4-tap bilinear blur_down diverged from 9-tap tent by {max_diff}"
    );
}

#[test]
fn pyramid_upsample_matches_full_chain_blurred_texture() {
    let mut renderer = renderer();
    let whole = Rect::from_size(SIZE.into());
    let stripes = picture(&mut renderer, None);
    let mut shared = Chain::pyramid(&mut renderer, SIZE.into(), 5).expect("pyramid");
    shared
        .blur(&mut renderer, &stripes, &[whole])
        .expect("down");

    for (halvings, spread, whole_size) in [(4, 0.656_f32, false), (3, 0.8, true), (5, 1.0, false)] {
        let upsampled = shared
            .upsample(&mut renderer, halvings, spread, whole_size)
            .expect("upsample");
        let mut full = Chain::new(&mut renderer, SIZE.into(), halvings, spread, whole_size)
            .expect("full chain");
        full.blur(&mut renderer, &stripes, &[whole]).expect("full");
        assert_eq!(upsampled.size(), full.blurred().size());
        let (_, _, up_px) = light(&mut renderer, &upsampled);
        let (_, _, full_px) = light(&mut renderer, full.blurred());
        let max_diff = up_px
            .iter()
            .zip(&full_px)
            .flat_map(|(a, b)| a.iter().zip(b).map(|(x, y)| (x - y).abs()))
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 1e-4,
            "pyramid upsample ({halvings}, {spread}, {whole_size}) differed by {max_diff}"
        );
    }
}

#[test]
fn upsample_into_reuses_destination_and_scratch_in_place() {
    let mut renderer = renderer();
    let whole = Rect::from_size(SIZE.into());
    let stripes = picture(&mut renderer, None);
    let mut shared = Chain::pyramid(&mut renderer, SIZE.into(), 5).expect("pyramid");
    shared
        .blur(&mut renderer, &stripes, &[whole])
        .expect("down");

    let mut dst = None;
    let mut scratch = Vec::new();
    let first = shared
        .upsample_into(&mut renderer, 5, 0.9, 2, &mut dst, &mut scratch)
        .expect("first upsample");
    assert_eq!(first.size(), shared.upsample_size(2).expect("quarter size"));
    let scratch3 = scratch[3].as_ref().expect("level 3 scratch").clone();
    let scratch4 = scratch[4].as_ref().expect("level 4 scratch").clone();

    let second = shared
        .upsample_into(&mut renderer, 4, 0.6, 2, &mut dst, &mut scratch)
        .expect("second upsample");
    assert!(
        second.same(&first),
        "upsample_into must reuse same-size dst texture in place"
    );
    assert!(
        scratch[3].as_ref().is_some_and(|tex| tex.same(&scratch3)),
        "upsample_into must reuse intermediate scratch textures in place"
    );
    assert!(scratch[4].as_ref().is_some_and(|tex| tex.same(&scratch4)));
}

#[test]
fn a_rectangle_halved_keeps_every_texel_it_touches() {
    let halved = halved_out(Rect::new((3, 4).into(), (2, 1).into()));
    assert_eq!(halved, Rect::new((1, 2).into(), (2, 1).into()));
    let halved = halved_out(Rect::new((-3, 0).into(), (1, 1).into()));
    assert_eq!(halved, Rect::new((-2, 0).into(), (1, 1).into()));
}

#[test]
fn halving_rounds_up_and_never_empties() {
    assert_eq!(halved((100, 30).into(), 2), (25, 8).into());
    assert_eq!(halved((5, 5).into(), 6), (1, 1).into());
    assert_eq!(halved((0, 7).into(), 0), (1, 7).into());
}

#[test]
fn thin_glyph_scrolling_at_default_clarity_spread_stays_free_of_aliasing_shimmer() {
    let mut renderer = renderer();
    let size = (96_i32, 96_i32);
    let whole = Rect::from_size(size.into());
    let (width, height) = (size.0 as usize, size.1 as usize);

    let mut peaks = Vec::new();
    for dx in 0..8usize {
        let mut bytes = vec![0u8; width * height * 4];
        for px in bytes.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        let mut put = |x: usize, y: usize| {
            let at = (y * width + x) * 4;
            bytes[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
        };
        let (ox, oy) = (40 + dx, 40);
        for y in 0..9 {
            put(ox, oy + y);
            put(ox + 6, oy + y);
        }
        for x in 0..7 {
            put(ox + x, oy + 4);
        }
        let src = renderer
            .import_memory(
                &bytes,
                ABGR,
                (width as u32, height as u32),
                width * 4,
                false,
            )
            .expect("glyph uploads");
        let mut chain = Chain::new(&mut renderer, size.into(), 3, 0.656, true).expect("chain");
        chain.blur(&mut renderer, &src, &[whole]).expect("blur");
        let (_, _, halves) = light(&mut renderer, chain.blurred());
        let peak = halves.iter().map(|texel| texel[0]).fold(0.0_f32, f32::max);
        peaks.push(peak);
    }
    let min_peak = peaks.iter().copied().fold(f32::INFINITY, f32::min);
    let max_peak = peaks.iter().copied().fold(0.0_f32, f32::max);
    let mean = peaks.iter().sum::<f32>() / peaks.len() as f32;
    let ripple = (max_peak - min_peak) / mean;
    assert!(
        ripple < 0.08,
        "thin glyph peak pulsed by {:.1}% across 1 px scroll steps (peaks={peaks:?})",
        ripple * 100.0
    );
}

#[test]
fn half_res_gaussian_allocates_half_size_and_updates_in_place() {
    let mut renderer = renderer();
    let whole = Rect::from_size(SIZE.into());
    let stripes = picture(&mut renderer, None);
    let mut chain = Chain::new(&mut renderer, SIZE.into(), 0, 6.0, true).expect("half gaussian");
    assert_eq!(chain.levels(), 0);
    assert_eq!(chain.blurred().size(), (199, 131));
    assert!(chain.set_blur(0, 10.0));
    assert!(!chain.set_blur(0, 3.0));
    assert!(!chain.set_blur(2, 1.0));

    chain.blur(&mut renderer, &stripes, &[whole]).expect("blur");
    let (_, _, wide) = light(&mut renderer, chain.blurred());
    let wide_spread = wide.iter().map(|t| t[0]).fold(0.0_f32, f32::max)
        - wide.iter().map(|t| t[0]).fold(f32::INFINITY, f32::min);
    assert!(chain.set_blur(0, 4.5));
    chain.blur(&mut renderer, &stripes, &[whole]).expect("blur");
    let (_, _, tight) = light(&mut renderer, chain.blurred());
    let tight_spread = tight.iter().map(|t| t[0]).fold(0.0_f32, f32::max)
        - tight.iter().map(|t| t[0]).fold(f32::INFINITY, f32::min);
    assert!(
        tight_spread > wide_spread + 0.02,
        "narrower half-res Gaussian sigma should preserve more contrast: tight={tight_spread}, wide={wide_spread}"
    );
}

#[test]
fn blur_pyramid_skips_inactive_down_levels_and_repopulates_when_regrown() {
    let mut renderer = renderer();
    let whole = Rect::from_size(SIZE.into());
    let lit = Rect::new((120, 80).into(), (48, 36).into());
    let before = picture(&mut renderer, None);
    let after = picture(&mut renderer, Some(lit));

    let mut chain = Chain::new(&mut renderer, SIZE.into(), 5, 1.0, false).expect("5-level chain");
    chain.blur(&mut renderer, &before, &[whole]).expect("seed");
    renderer.flush().expect("flush seed");

    // Lower active_halvings from 5 to 2: blur() must only execute 2 down passes
    // (blur_first + 1 blur_down) instead of all 5 allocated levels.
    assert!(chain.set_blur(2, 1.0));
    renderer.time_passes(true);
    let _ = renderer.take_gpu_passes();
    chain.blur(&mut renderer, &after, &[whole]).expect("blur 2");
    renderer.flush().expect("flush 2");
    let _ = pixels(&mut renderer, chain.blurred());
    let _ = renderer.take_gpu_time();
    let passes = renderer.take_gpu_passes();
    if !passes.is_empty() {
        let down_passes = passes
            .iter()
            .filter(|(pass, _)| pass.what == "blur_first" || pass.what == "blur_down")
            .count();
        assert_eq!(
            down_passes, 2,
            "active_halvings=2 must run only 2 down passes, got {passes:?}"
        );
    }
    renderer.time_passes(false);

    // Growing active_halvings back to 5 and calling reblur_up must populate
    // down[2..5] from the updated picture so output matches a fresh 5-level chain.
    assert!(chain.set_blur(5, 1.0));
    chain.reblur_up(&mut renderer).expect("reblur_up 5");
    let mut fresh = Chain::new(&mut renderer, SIZE.into(), 5, 1.0, false).expect("fresh 5-level");
    fresh.blur(&mut renderer, &after, &[whole]).expect("fresh");
    assert_eq!(
        pixels(&mut renderer, chain.blurred()),
        pixels(&mut renderer, fresh.blurred()),
        "reblur_up after lowering and regrowing active_halvings must not read stale down levels"
    );

    // Lower to 2, update picture with a different highlight, then regrow to 5
    // via partial-damage blur(): deeper levels must refresh to match fresh.
    let lit2 = Rect::new((260, 150).into(), (40, 32).into());
    let after2 = picture(&mut renderer, Some(lit2));
    assert!(chain.set_blur(2, 1.0));
    chain
        .blur(&mut renderer, &after2, &[whole])
        .expect("blur 2 after2");
    assert!(chain.set_blur(5, 1.0));
    chain
        .blur(&mut renderer, &after2, &[lit2])
        .expect("partial blur 5");
    fresh
        .blur(&mut renderer, &after2, &[whole])
        .expect("fresh after2");
    assert_eq!(
        pixels(&mut renderer, chain.blurred()),
        pixels(&mut renderer, fresh.blurred()),
        "partial blur after regrowing active_halvings must refresh skipped levels"
    );
}
