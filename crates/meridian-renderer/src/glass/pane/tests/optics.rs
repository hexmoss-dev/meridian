use super::super::*;
use super::{placed, renderer};
use meridian_vulkan::{Region, Renderer};

#[test]
fn optical_rim_glows_smoothly_without_dark_outer_stroke_and_stops_on_attached_edges() {
    const SIZE: u32 = 128;
    let mut renderer = renderer();
    let bytes = [90u8, 120, 140, 255].repeat((SIZE * SIZE) as usize);
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("backdrop uploads");
    let size = f64::from(SIZE);
    let mut draw = |runs_on: [f32; 4], contrast: Contrast| {
        let shown = crate::gpu::texture(
            &mut renderer,
            "optical_rim",
            (SIZE.cast_signed(), SIZE.cast_signed()),
        )
        .expect("target");
        let params = glass::Params {
            rimmed: 1.0,
            scale: 1.0,
            bezel: 14.0,
            bend: 0.0,
            refraction: 0.5,
            runs_on,
            ..pane_params(
                (size, size).into(),
                (0.0, 0.0),
                (size, size),
                ([64.0; 4], 0.0),
                contrast,
                0.5,
                1.0,
            )
        };
        crate::scene::pass(
            &mut renderer,
            &glass::SHADER,
            &params,
            Some(&behind),
            &shown,
        )
        .expect("draws");
        let mut at = |x: u32, y: u32| -> [u8; 4] {
            let px = renderer
                .read(
                    &shown,
                    Region {
                        x,
                        y,
                        width: 1,
                        height: 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads");
            [px[0], px[1], px[2], px[3]]
        };
        // Along a 128px circle, (19,19), (64,0), (108,19), and (0,64) all sit at depth ~0.5px.
        (at(19, 19), at(64, 0), at(108, 19), at(0, 64), at(64, 64))
    };
    let (tl, top, tr, left, center) = draw([0.0; 4], Contrast::Dark);
    assert!(
        tl[1] > top[1] + 5 && top[1] > tr[1] + 15 && top[1] > center[1] + 10,
        "45-degree diagonal glint should peak on top-left arc and fade across top into shadowed top-right: tl={tl:?}, top={top:?}, tr={tr:?}, center={center:?}"
    );
    assert!(
        top[1].abs_diff(left[1]) <= 1,
        "45-degree diagonal light should treat top and left edges symmetrically: top={top:?}, left={left:?}"
    );
    assert!(
        tr[1] >= center[1].saturating_sub(5),
        "frosted dark glass must not draw a harsh dark outer stroke on shadowed edges: tr={tr:?}, center={center:?}"
    );
    let (light_lit, _, light_shadowed, _, light_center) = draw([0.0; 4], Contrast::Light);
    assert!(
        light_lit[1] >= light_center[1] && light_shadowed[1] < light_center[1],
        "light glass should glint cleanly on lit arcs and separate via orthogonal transmitted contour on off-light flanks: lit={light_lit:?}, shadowed={light_shadowed:?}, center={light_center:?}"
    );
    let (_, attached_top, _, _, attached_center) = draw([1.0, 0.0, 0.0, 0.0], Contrast::Dark);
    assert!(
        attached_top[1].abs_diff(attached_center[1]) <= 2,
        "attached top edge should suppress rim: top={attached_top:?}, center={attached_center:?}"
    );
}

#[test]
fn directional_bevel_rim_peaks_on_top_left_and_bottom_right_arcs() {
    const SIZE: u32 = 128;
    let mut renderer = renderer();
    let bytes = [60u8, 90, 140, 255].repeat((SIZE * SIZE) as usize);
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("backdrop uploads");
    let size = f64::from(SIZE);
    let shown = crate::gpu::texture(
        &mut renderer,
        "diagonal_rim",
        (SIZE.cast_signed(), SIZE.cast_signed()),
    )
    .expect("target");
    // Circle of radius 64 so 45-degree perimeter arcs sit at ~19 px from each corner.
    let params = glass::Params {
        rimmed: 1.0,
        scale: 1.0,
        bezel: 14.0,
        bend: 0.0,
        refraction: 0.5,
        ..pane_params(
            (size, size).into(),
            (0.0, 0.0),
            (size, size),
            ([64.0; 4], 0.0),
            Contrast::Dark,
            0.5,
            1.0,
        )
    };
    crate::scene::pass(
        &mut renderer,
        &glass::SHADER,
        &params,
        Some(&behind),
        &shown,
    )
    .expect("draws");
    let mut luma_at = |x: u32, y: u32| -> u16 {
        let px = renderer
            .read(
                &shown,
                Region {
                    x,
                    y,
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("reads");
        u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2])
    };
    // Along the 45-degree diagonals of a 128 px circle, r = 63.5 puts pixels at ~19 and ~108.
    let top_left = luma_at(19, 19);
    let bottom_right = luma_at(108, 108);
    let top_right = luma_at(108, 19);
    let bottom_left = luma_at(19, 108);
    assert!(
        top_left > top_right + 75 && top_left > bottom_left + 75,
        "top-left bevel arc should sparkle much brighter than off-diagonal arcs: tl={top_left}, br={bottom_right}, tr={top_right}, bl={bottom_left}"
    );
    assert!(
        bottom_right > top_right + 60 && bottom_right > bottom_left + 60,
        "bottom-right bevel arc should catch opposing diagonal highlight: tl={top_left}, br={bottom_right}, tr={top_right}, bl={bottom_left}"
    );
}

#[test]
fn low_refraction_rim_stays_directional_without_uniform_wire_border() {
    const SIZE: u32 = 128;
    let mut renderer = renderer();
    let bytes = [10u8, 14, 22, 255].repeat((SIZE * SIZE) as usize);
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("backdrop uploads");
    let size = f64::from(SIZE);
    let shown = crate::gpu::texture(
        &mut renderer,
        "low_refraction_rim",
        (SIZE.cast_signed(), SIZE.cast_signed()),
    )
    .expect("target");
    let (bezel, bend) = placed(size, 64.0, 1.0).bevel(0.25, Bend::Inward);
    let params = glass::Params {
        rimmed: 1.0,
        scale: 1.0,
        bezel: bezel as f32,
        bend: bend as f32,
        refraction: 0.25,
        ..pane_params(
            (size, size).into(),
            (0.0, 0.0),
            (size, size),
            ([64.0; 4], 0.0),
            Contrast::Adaptive,
            0.25,
            1.0,
        )
    };
    crate::scene::pass(
        &mut renderer,
        &glass::SHADER,
        &params,
        Some(&behind),
        &shown,
    )
    .expect("draws");
    let pixels = renderer
        .read(
            &shown,
            Region {
                x: 0,
                y: 0,
                width: SIZE,
                height: SIZE,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads");
    let luma = |x: u32, y: u32| -> u16 {
        let i = ((y * SIZE + x) * 4) as usize;
        u16::from(pixels[i]) + u16::from(pixels[i + 1]) + u16::from(pixels[i + 2])
    };
    let peak = |coords: [(u32, u32); 3]| {
        coords
            .into_iter()
            .map(|(x, y)| luma(x, y))
            .max()
            .unwrap_or(0)
    };
    let center = luma(64, 64);
    let top_left = peak([(19, 19), (20, 20), (21, 21)]);
    let bottom_right = peak([(108, 108), (107, 107), (106, 106)]);
    let top_right = peak([(108, 19), (107, 20), (106, 21)]);
    let bottom_left = peak([(19, 108), (20, 107), (21, 106)]);
    let tl_lift = top_left.saturating_sub(center);
    let br_lift = bottom_right.saturating_sub(center);
    let shadowed_lift = top_right
        .saturating_sub(center)
        .max(bottom_left.saturating_sub(center));
    assert!(
        tl_lift >= 25 && br_lift >= 20,
        "lit bevel arcs should catch specular light at refraction=0.25: center={center}, tl={top_left}, br={bottom_right}, tr={top_right}, bl={bottom_left}"
    );
    assert!(
        shadowed_lift <= 10 && tl_lift >= shadowed_lift.saturating_mul(4),
        "shadowed arcs must stay quiet without a uniform perimeter border at refraction=0.25: center={center}, tl={top_left}, br={bottom_right}, tr={top_right}, bl={bottom_left}"
    );
}

#[test]
fn rimmed_reach_covers_edge_spill_at_low_refraction() {
    let mut renderer = renderer();
    let blur = crate::gpu::texture(&mut renderer, "reach", (200, 200)).expect("texture");
    let shape = placed(200.0, 16.0, 1.0);
    let elements = Pane {
        id: Id::new(),
        inside_id: Id::new(),
        blur,
        history: Rc::new(History::default()),
        area: Rectangle::from_size((200, 200).into()),
        shape,
        contrast: Contrast::Dark,
        clarity: 0.5,
        refraction: 0.05,
        bend: Bend::Inward,
        white: 1.0,
        rimmed: true,
        lens: false,
        clip: None,
        normalize_alpha: false,
        behind: None,
    }
    .elements();
    assert!(
        elements[0].reach >= 25,
        "expected reach to cover bezel + 4px spill, got {}",
        elements[0].reach
    );
}

fn sample_clear_lens(
    renderer: &mut Renderer,
    ground: [u8; 4],
    stripe: [u8; 4],
    contrast: Contrast,
    shader: &'static meridian_vulkan::Shader,
) -> ([u8; 4], [u8; 4], [u8; 4], [u8; 4]) {
    const WIDTH: u32 = 96;
    const HEIGHT: u32 = 48;
    let mut bytes = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
    for y in 0..HEIGHT {
        let color = if (HEIGHT / 2 - 4..HEIGHT / 2 + 4).contains(&y) {
            stripe
        } else {
            ground
        };
        for _ in 0..WIDTH {
            bytes.extend_from_slice(&color);
        }
    }
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (WIDTH, HEIGHT),
            WIDTH as usize * 4,
            false,
        )
        .expect("lens backdrop uploads");
    let shown = crate::gpu::texture(
        renderer,
        "clear_lens",
        (WIDTH.cast_signed(), HEIGHT.cast_signed()),
    )
    .expect("target");
    let size = (f64::from(WIDTH), f64::from(HEIGHT));
    let shape = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), size.into()),
        radii: [f64::from(HEIGHT) * 0.5; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let (bezel, bend) = shape.bevel(0.5, Bend::Inward);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        scale: 1.0,
        rimmed: 1.0,
        lens: 1.0,
        refraction: 0.5,
        ..pane_params(
            size.into(),
            (0.0, 0.0),
            size,
            (shape.radii, 0.0),
            contrast,
            0.0,
            1.0,
        )
    };
    crate::scene::pass(renderer, shader, &params, Some(&behind), &shown).expect("lens draws");
    let mut at = |x: u32, y: u32| -> [u8; 4] {
        let px = renderer
            .read(
                &shown,
                Region {
                    x,
                    y,
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("reads");
        [px[0], px[1], px[2], px[3]]
    };
    (
        at(WIDTH / 2, HEIGHT / 2),
        at(WIDTH / 2, 0),
        at(WIDTH / 2, 1),
        at(WIDTH / 2, 14),
    )
}

#[test]
fn clear_optical_lens_preserves_sharp_content_and_draws_rim_in_light_and_dark() {
    let mut renderer = renderer();
    let light_ground = [242u8, 244, 248, 255];
    let dark_ground = [28u8, 30, 36, 255];
    let accent_stripe = [20u8, 122, 216, 255];

    let (light_center, light_outer_top, _, light_ground_inside) = sample_clear_lens(
        &mut renderer,
        light_ground,
        accent_stripe,
        Contrast::Light,
        &glass::SHADER,
    );
    for ch in 0..3 {
        assert!(
            light_center[ch].abs_diff(accent_stripe[ch]) <= 2,
            "light clear lens clouded interior stripe: got {light_center:?}, expected {accent_stripe:?}"
        );
    }
    assert!(
        light_outer_top[1] < light_ground_inside[1],
        "light clear lens outer edge should separate against bright ground: outer={light_outer_top:?}, ground={light_ground_inside:?}"
    );
    let (light_inside_center, _, _, _) = sample_clear_lens(
        &mut renderer,
        light_ground,
        accent_stripe,
        Contrast::Light,
        &glass_inside::SHADER,
    );
    assert_eq!(light_inside_center, accent_stripe);

    let (dark_center, dark_top, dark_rim_inner, dark_ground_inside) = sample_clear_lens(
        &mut renderer,
        dark_ground,
        accent_stripe,
        Contrast::Dark,
        &glass::SHADER,
    );
    for ch in 0..3 {
        assert!(
            dark_center[ch].abs_diff(accent_stripe[ch]) <= 2,
            "dark clear lens darkened interior stripe: got {dark_center:?}, expected {accent_stripe:?}"
        );
    }
    assert!(
        dark_top[1].max(dark_rim_inner[1]) > dark_ground_inside[1] + 15,
        "dark clear lens top rim should catch specular light: top={dark_top:?}, inner={dark_rim_inner:?}, ground={dark_ground_inside:?}"
    );
    let (dark_inside_center, _, _, _) = sample_clear_lens(
        &mut renderer,
        dark_ground,
        accent_stripe,
        Contrast::Dark,
        &glass_inside::SHADER,
    );
    assert_eq!(dark_inside_center, accent_stripe);
}

#[test]
fn clear_optical_lens_refracts_and_disperses_along_the_curved_bevel() {
    const RAMP: u32 = 128;
    let mut renderer = renderer();
    let ramp_bytes: Vec<u8> = (0..RAMP)
        .flat_map(|_| {
            (0..RAMP).flat_map(|x| {
                let v = (x * 2).min(255) as u8;
                [v, v, v, 255]
            })
        })
        .collect();
    let ramp = renderer
        .import_memory(
            &ramp_bytes,
            u32::from_le_bytes(*b"AB24"),
            (RAMP, RAMP),
            RAMP as usize * 4,
            false,
        )
        .expect("ramp uploads");
    let shown = crate::gpu::texture(
        &mut renderer,
        "lens_ramp",
        (RAMP.cast_signed(), RAMP.cast_signed()),
    )
    .expect("target");
    let size = f64::from(RAMP);
    let (bezel, bend) = placed(size, 0.0, 1.0).bevel(0.8, Bend::Inward);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        rimmed: 0.0,
        lens: 1.0,
        ..pane_params(
            (size, size).into(),
            (0.0, 0.0),
            (size, size),
            ([32.0; 4], 0.0),
            Contrast::Dark,
            0.0,
            1.0,
        )
    };
    crate::scene::pass(&mut renderer, &glass::SHADER, &params, Some(&ramp), &shown)
        .expect("lens ramp draws");
    let row = renderer
        .read(
            &shown,
            Region {
                x: 0,
                y: RAMP / 2,
                width: 68,
                height: 1,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads");
    let px = |x: usize| &row[x * 4..x * 4 + 4];
    assert!(
        px(1)[1] > px(15)[1],
        "clear lens bevel should refract interior brightness to lip: x1={:?}, x15={:?}",
        px(1),
        px(15)
    );
    // Straight edges carry zero corner-modulated dispersion so vertical strokes stay fringe-free.
    assert_eq!(px(1)[0], px(1)[2]);
    assert_eq!(px(30)[0], px(30)[2]);
    // Curved 45-degree lens corner shows subtle normal physical dispersion (blue > red).
    let corner = renderer
        .read(
            &shown,
            Region {
                x: 11,
                y: 11,
                width: 1,
                height: 1,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads corner");
    assert!(
        corner[2] > corner[0],
        "clear lens curved corner should show subtle normal dispersion (blue > red): corner={corner:?}"
    );
    // Convex interior magnification pulls samples toward shape center x = 64.
    assert!(
        px(30)[1] > 62,
        "clear lens interior should magnify toward center: x30={:?}",
        px(30)
    );
    assert!(
        px(64)[1].abs_diff(128) <= 2,
        "clear lens center stays anchored: x64={:?}",
        px(64)
    );
}

#[test]
fn optical_rim_scales_specular_width_with_object_size() {
    let mut renderer = renderer();
    let measure_arc_profile =
        |renderer: &mut Renderer, side: u32, radius: f64, start: u32| -> Vec<u8> {
            let bytes = [40u8, 60, 80, 255].repeat((side * side) as usize);
            let behind = renderer
                .import_memory(
                    &bytes,
                    u32::from_le_bytes(*b"AB24"),
                    (side, side),
                    side as usize * 4,
                    false,
                )
                .expect("backdrop uploads");
            let shown = crate::gpu::texture(
                renderer,
                "size_rim",
                (side.cast_signed(), side.cast_signed()),
            )
            .expect("target");
            let sz = f64::from(side);
            let params = glass::Params {
                rimmed: 1.0,
                scale: 1.0,
                bezel: 0.0,
                bend: 0.0,
                refraction: 0.5,
                ..pane_params(
                    (sz, sz).into(),
                    (0.0, 0.0),
                    (sz, sz),
                    ([radius; 4], 0.0),
                    Contrast::Dark,
                    0.5,
                    1.0,
                )
            };
            crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
                .expect("draws");
            (0..6u32)
                .map(|step| {
                    renderer
                        .read(
                            &shown,
                            Region {
                                x: start + step,
                                y: start + step,
                                width: 1,
                                height: 1,
                            },
                        )
                        .and_then(|r| r.rgba())
                        .expect("reads")[1]
                })
                .collect()
        };
    let small = measure_arc_profile(&mut renderer, 32, 16.0, 5);
    let large = measure_arc_profile(&mut renderer, 240, 24.0, 7);
    let small_peak = small[0].saturating_sub(small[5]);
    let large_peak = large[0].saturating_sub(large[5]);
    let small_shoulder = small[1].saturating_sub(small[5]);
    let large_shoulder = large[1].saturating_sub(large[5]);
    assert!(
        large_peak > small_peak + 10 && large_shoulder > small_shoulder + 2,
        "large glass surface should have a wider glint core than a compact pill: small={small:?} (peak {small_peak}, shoulder {small_shoulder}), large={large:?} (peak {large_peak}, shoulder {large_shoulder})"
    );
}

#[test]
fn optical_rim_modulates_with_clarity_and_refraction() {
    let mut renderer = renderer();
    let side = 160u32;
    let bytes = [40u8, 60, 80, 255].repeat((side * side) as usize);
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (side, side),
            side as usize * 4,
            false,
        )
        .expect("backdrop uploads");
    let shown = crate::gpu::texture(
        &mut renderer,
        "rim_mod",
        (side.cast_signed(), side.cast_signed()),
    )
    .expect("dst");
    let sz = f64::from(side);
    let sample = |renderer: &mut Renderer, clarity: f32, refraction: f32| -> (u8, u8) {
        let (bezel, bend) = placed(sz, 24.0, 1.0).bevel(refraction, Bend::Inward);
        let params = glass::Params {
            rimmed: 1.0,
            scale: 1.0,
            bezel: bezel as f32,
            bend: bend as f32,
            refraction,
            ..pane_params(
                (sz, sz).into(),
                (0.0, 0.0),
                (sz, sz),
                ([24.0; 4], 0.0),
                Contrast::Dark,
                clarity,
                1.0,
            )
        };
        crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
            .expect("draws");
        let mut at = |x: u32, y: u32| -> u8 {
            renderer
                .read(
                    &shown,
                    Region {
                        x,
                        y,
                        width: 1,
                        height: 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads")[1]
        };
        // Along the 45-degree top-left arc of a 160px r=24 rounded rect, (7,7) sits at depth ~0.8px
        // and (8,8) sits at depth ~2.2px.
        let peak = at(7, 7);
        let lip_shoulder = at(8, 8);
        let inner = at(side / 2, side / 2);
        (
            peak.saturating_sub(inner),
            lip_shoulder.saturating_sub(inner),
        )
    };

    let (frosted_flat, flat_shoulder) = sample(&mut renderer, 0.0, 0.0);
    let (balanced, _) = sample(&mut renderer, 0.5, 0.5);
    let (clear_curved, curved_shoulder) = sample(&mut renderer, 1.0, 1.0);
    let (frosted_curved, _) = sample(&mut renderer, 0.0, 1.0);
    let (clear_flat, clear_flat_shoulder) = sample(&mut renderer, 1.0, 0.0);

    assert!(
        clear_curved > balanced + 35 && balanced > frosted_flat + 15,
        "rim specular should ramp from calm frosted/balanced to luminous crystal: c0r0={frosted_flat}, c50r50={balanced}, c100r100={clear_curved}"
    );
    assert!(
        clear_flat > frosted_flat + 15,
        "clarity must modulate rim specular: c0r0={frosted_flat}, c100r0={clear_flat}"
    );
    assert!(
        frosted_curved > frosted_flat + 10,
        "refraction must modulate rim specular: c0r0={frosted_flat}, c0r100={frosted_curved}"
    );
    assert!(
        balanced < 105,
        "midpoint 50%/50% rim lift should stay refined instead of harsh white: lift={balanced}"
    );
    assert!(
        curved_shoulder > clear_flat_shoulder + 5 && flat_shoulder <= 5,
        "curved bevel Fresnel should roll smoothly inward while r=0 decays tightly: c100r100={curved_shoulder}, c100r0={clear_flat_shoulder}, c0r0={flat_shoulder}"
    );
}

#[test]
fn pane_emits_single_texture_glass_and_sets_magnification_reach() {
    let mut renderer = renderer();
    let blur = crate::gpu::texture(&mut renderer, "blur", (200, 200)).expect("blur");
    let make_pane = |clarity: f32, refraction: f32, lens: bool, at_edge: [bool; 4]| {
        Pane {
            id: Id::new(),
            inside_id: Id::new(),
            blur: blur.clone(),
            history: Rc::new(History::default()),
            area: Rectangle::from_size((200, 200).into()),
            shape: Placed {
                at_edge,
                ..placed(200.0, 16.0, 1.0)
            },
            contrast: Contrast::Dark,
            clarity,
            refraction,
            bend: Bend::Inward,
            white: 1.0,
            rimmed: true,
            lens,
            clip: None,
            normalize_alpha: false,
            behind: None,
        }
        .elements()
    };

    for (clarity, refraction, lens) in [
        (0.8, 0.5, false),
        (0.5, 0.5, false),
        (0.8, 0.5, true),
        (0.8, 0.0, false),
    ] {
        let els = make_pane(clarity, refraction, lens, [false; 4]);
        assert_eq!(els.len(), 2);
        assert!(matches!(
            els[0].draw,
            Draw::Effect {
                shader,
                input: Input::Texture(_),
                ..
            } if shader.name == glass::SHADER.name
        ));
        assert!(matches!(
            els[1].draw,
            Draw::Effect {
                shader,
                input: Input::Texture(_),
                ..
            } if shader.name == glass_inside::SHADER.name
        ));
        if lens {
            assert!(els[1].reach > 0, "convex lens interior needs reach > 0");
        } else {
            assert_eq!(
                els[1].reach, 0,
                "flat frosted glass interior must not magnify"
            );
        }
    }

    let attached = make_pane(0.8, 0.5, true, [true; 4]);
    assert_eq!(
        attached[1].reach, 0,
        "fully attached lens clamps magnification on runs_on axes"
    );
}

#[test]
fn optical_rim_preserves_backdrop_oklab_chroma_without_chalking() {
    const SIZE: u32 = 128;
    let mut renderer = renderer();
    let sz = f64::from(SIZE);
    let sample_rim = |renderer: &mut Renderer, color: [u8; 4]| -> ([u8; 4], [u8; 4]) {
        let behind = renderer
            .import_memory(
                &color.repeat((SIZE * SIZE) as usize),
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("backdrop uploads");
        let shown = crate::gpu::texture(
            renderer,
            "oklab_rim",
            (SIZE.cast_signed(), SIZE.cast_signed()),
        )
        .expect("target");
        let params = glass::Params {
            rimmed: 1.0,
            scale: 1.0,
            bezel: 14.0,
            bend: 0.0,
            refraction: 0.7,
            ..pane_params(
                (sz, sz).into(),
                (0.0, 0.0),
                (sz, sz),
                ([20.0; 4], 0.0),
                Contrast::Dark,
                0.7,
                1.0,
            )
        };
        crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
            .expect("draws");
        let mut at = |x: u32, y: u32| -> [u8; 4] {
            let px = renderer
                .read(
                    &shown,
                    Region {
                        x,
                        y,
                        width: 1,
                        height: 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads");
            [px[0], px[1], px[2], px[3]]
        };
        (at(SIZE / 2, 0), at(SIZE / 2, SIZE / 2))
    };

    // Linear blue sky and warm amber inputs (encoded sRGB via pow(1/2.2)).
    let (sky_rim, sky_mid) = sample_rim(&mut renderer, [26, 72, 152, 255]);
    assert!(
        sky_rim[2] > sky_mid[2] + 15 && sky_rim[2] > sky_rim[0].saturating_add(45),
        "rim over blue sky should glow cool ice-blue rather than chalk white: rim={sky_rim:?} mid={sky_mid:?}"
    );
    let (amber_rim, amber_mid) = sample_rim(&mut renderer, [152, 24, 4, 255]);
    assert!(
        amber_rim[0] > amber_mid[0] + 15 && amber_rim[0] > amber_rim[2].saturating_add(45),
        "rim over warm amber should glow warm gold rather than chalk white: rim={amber_rim:?} mid={amber_mid:?}"
    );
}

#[test]
fn clear_lens_uses_unified_linear_glint_without_hardcoded_black_stroke() {
    const WIDTH: u32 = 64;
    const HEIGHT: u32 = 32;
    let mut renderer = renderer();
    let behind = renderer
        .import_memory(
            &[80u8, 80, 80, 255].repeat((WIDTH * HEIGHT) as usize),
            u32::from_le_bytes(*b"AB24"),
            (WIDTH, HEIGHT),
            WIDTH as usize * 4,
            false,
        )
        .expect("backdrop uploads");
    let shown = crate::gpu::texture(
        &mut renderer,
        "lens_rim",
        (WIDTH.cast_signed(), HEIGHT.cast_signed()),
    )
    .expect("target");
    let size = (f64::from(WIDTH), f64::from(HEIGHT));
    let shape = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), size.into()),
        radii: [f64::from(HEIGHT) * 0.5; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let (bezel, bend) = shape.bevel(0.5, Bend::Inward);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        scale: 1.0,
        rimmed: 1.0,
        lens: 1.0,
        refraction: 0.5,
        ..pane_params(
            size.into(),
            (0.0, 0.0),
            size,
            (shape.radii, 0.0),
            Contrast::Dark,
            0.5,
            1.0,
        )
    };
    crate::scene::pass(
        &mut renderer,
        &glass::SHADER,
        &params,
        Some(&behind),
        &shown,
    )
    .expect("lens draws");
    let col = renderer
        .read(
            &shown,
            Region {
                x: WIDTH / 2,
                y: 0,
                width: 1,
                height: HEIGHT,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads");
    let luma = |y: usize| col[y * 4 + 1];
    let outer = luma(0);
    let mid = luma(HEIGHT as usize / 2);
    assert!(
        outer > mid + 15,
        "clear lens outer edge should catch smooth linear glint without a hardcoded black stroke: outer={outer}, mid={mid}"
    );
}

#[test]
fn adaptive_optical_rim_separates_on_white_with_orthogonal_contour_and_stays_clean_on_black() {
    const SIZE: u32 = 128;
    let mut renderer = renderer();
    let mut sample_rim = |bg: [u8; 4]| -> ([u8; 4], [u8; 4], [u8; 4], [u8; 4]) {
        let bytes = bg.repeat((SIZE * SIZE) as usize);
        let behind = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("backdrop uploads");
        let shown = crate::gpu::texture(
            &mut renderer,
            "adaptive_rim",
            (SIZE.cast_signed(), SIZE.cast_signed()),
        )
        .expect("target");
        let size = f64::from(SIZE);
        let params = glass::Params {
            rimmed: 1.0,
            scale: 1.0,
            bezel: 14.0,
            bend: 0.0,
            refraction: 0.5,
            ..pane_params(
                (size, size).into(),
                (0.0, 0.0),
                (size, size),
                ([64.0; 4], 0.0),
                Contrast::Adaptive,
                0.5,
                1.0,
            )
        };
        crate::scene::pass(
            &mut renderer,
            &glass::SHADER,
            &params,
            Some(&behind),
            &shown,
        )
        .expect("draws");
        let mut at = |x: u32, y: u32| -> [u8; 4] {
            let px = renderer
                .read(
                    &shown,
                    Region {
                        x,
                        y,
                        width: 1,
                        height: 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads");
            [px[0], px[1], px[2], px[3]]
        };
        (at(19, 19), at(64, 0), at(108, 19), at(64, 64))
    };

    let (black_lit, black_top, black_shadowed, black_center) = sample_rim([0, 0, 0, 255]);
    assert!(
        black_lit[1] > black_top[1] + 5
            && black_top[1] > 20
            && black_shadowed[1] == 0
            && black_center[1] == 0,
        "adaptive glass over pure black should glint on lit arc with zero dark halo on shadowed flank: lit={black_lit:?} top={black_top:?} shadowed={black_shadowed:?} center={black_center:?}"
    );

    let (white_lit, _, white_shadowed, white_center) = sample_rim([255, 255, 255, 255]);
    assert!(
        white_lit[1] >= 253 && white_shadowed[1] < white_center[1].saturating_sub(8),
        "adaptive glass over pure white should stay clean on lit arc and separate via orthogonal contour on shadowed flank: lit={white_lit:?} shadowed={white_shadowed:?} center={white_center:?}"
    );
}

#[test]
fn smooth_fresnel_rim_decays_monotonically_without_horizontal_bar_or_box_step() {
    const WIDTH: u32 = 320;
    const HEIGHT: u32 = 80;
    let mut renderer = renderer();
    let bytes = [14u8, 18, 28, 255].repeat((WIDTH * HEIGHT) as usize);
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (WIDTH, HEIGHT),
            WIDTH as usize * 4,
            false,
        )
        .expect("backdrop uploads");
    let shown = crate::gpu::texture(
        &mut renderer,
        "smooth_fresnel_pill",
        (WIDTH.cast_signed(), HEIGHT.cast_signed()),
    )
    .expect("target");
    let size = (f64::from(WIDTH), f64::from(HEIGHT));
    let shape = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), size.into()),
        radii: [f64::from(HEIGHT) * 0.5; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 2.0,
        at_edge: [false; 4],
    };
    let (bezel, bend) = shape.bevel(0.25, Bend::Inward);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        scale: 2.0,
        rimmed: 1.0,
        refraction: 0.25,
        ..pane_params(
            size.into(),
            (0.0, 0.0),
            size,
            (shape.radii, 0.0),
            Contrast::Adaptive,
            0.25,
            1.0,
        )
    };
    crate::scene::pass(
        &mut renderer,
        &glass::SHADER,
        &params,
        Some(&behind),
        &shown,
    )
    .expect("pill draws");
    let pixels = renderer
        .read(
            &shown,
            Region {
                x: 0,
                y: 0,
                width: WIDTH,
                height: HEIGHT,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads pill");
    let luma = |x: u32, y: u32| -> u16 {
        let i = ((y * WIDTH + x) * 4) as usize;
        u16::from(pixels[i]) + u16::from(pixels[i + 1]) + u16::from(pixels[i + 2])
    };
    let center = luma(WIDTH / 2, HEIGHT / 2);
    // Along the 45-degree top-left pill arc, (12,12) sits at depth ~1.1px and steps inward by ~1.41px per pixel.
    let tl_radial: Vec<u16> = (0..6u32).map(|step| luma(12 + step, 12 + step)).collect();
    let top_mid = luma(WIDTH / 2, 0);
    let tr_shadow = luma(WIDTH - 13, 12);
    let tl_lift = tl_radial[0].saturating_sub(center);
    let top_mid_lift = top_mid.saturating_sub(center);
    assert!(
        tl_lift >= 25 && tl_lift * 2 >= top_mid_lift * 3,
        "lit 45-degree pill arc should catch stronger glint than straight top middle: center={center}, tl={tl_radial:?}, top_mid={top_mid}"
    );
    assert!(
        tl_radial[0] > tl_radial[1]
            && tl_radial[1] > tl_radial[2]
            && tl_radial.windows(2).all(|pair| pair[0] >= pair[1]),
        "smooth Fresnel rim must decay monotonically inward without a flat box-step plateau: tl={tl_radial:?}"
    );
    assert!(
        tr_shadow >= center.saturating_sub(8) && tr_shadow.saturating_sub(center) <= 6,
        "shadowed pill arc must stay quiet without any harsh dark outer stroke or wire border: center={center}, tr={tr_shadow}"
    );
}

#[test]
fn hdr_lens_rim_preserves_headroom_without_seam_at_band_edge() {
    const WIDTH: u32 = 128;
    const HEIGHT: u32 = 64;
    let mut renderer = renderer();
    // Linear 0.64 (~2.56x above SDR white 0.25) gamma-2.2 encoded as 0.64^(1/2.2) ~= 0.8165 -> f16 0x3a88.
    let encoded_hdr: u16 = 0x3a88;
    let hdr_texel: Vec<u8> = [encoded_hdr, encoded_hdr, encoded_hdr, 0x3c00]
        .iter()
        .flat_map(|h| h.to_le_bytes())
        .collect();
    let behind = renderer
        .import_memory(
            &hdr_texel.repeat((WIDTH * HEIGHT) as usize),
            u32::from_le_bytes(*b"AB4H"),
            (WIDTH, HEIGHT),
            WIDTH as usize * 8,
            false,
        )
        .expect("hdr lens backdrop uploads");
    let shown = crate::gpu::texture_of(
        &mut renderer,
        "hdr_lens_rim",
        drm_fourcc::DrmFourcc::Abgr16161616f,
        (WIDTH.cast_signed(), HEIGHT.cast_signed()),
    )
    .expect("fp16 target");
    let size = (f64::from(WIDTH), f64::from(HEIGHT));
    let shape = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), size.into()),
        radii: [f64::from(HEIGHT) * 0.5; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let (bezel, bend) = shape.bevel(0.5, Bend::Inward);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        scale: 1.0,
        rimmed: 1.0,
        lens: 1.0,
        refraction: 0.5,
        ..pane_params_in(
            size.into(),
            (0.0, 0.0),
            size,
            (shape.radii, 0.0),
            Contrast::Adaptive,
            0.5,
            0.25,
            true,
        )
    };
    crate::scene::pass(
        &mut renderer,
        &glass::SHADER,
        &params,
        Some(&behind),
        &shown,
    )
    .expect("hdr lens draws");
    let col = renderer
        .read_halves(
            &shown,
            Region {
                x: WIDTH / 2,
                y: 0,
                width: 1,
                height: HEIGHT,
            },
        )
        .and_then(|r| r.halves())
        .expect("reads fp16 lens column");
    let rim_edge = (f64::from(HEIGHT) * 0.18).min(bezel).max(5.0).floor() as usize;
    let inside_rim = col[rim_edge.saturating_sub(1)][1];
    let outside_rim = col[rim_edge + 1][1];
    let center = col[HEIGHT as usize / 2][1];
    assert!(
        center > 0.78,
        "HDR center must retain above-SDR-white brightness, got {center}"
    );
    assert!(
        inside_rim >= outside_rim - 0.03 && (inside_rim - outside_rim).abs() < 0.06,
        "HDR lens rim must meet interior smoothly without darkening cliff at y={rim_edge}: inside={inside_rim}, outside={outside_rim}, center={center}"
    );
}

#[test]
fn bt2020_oklab_rim_preserves_blue_and_amber_hue() {
    const SIZE: u32 = 128;
    let mut renderer = renderer();
    let sample_rim = |renderer: &mut Renderer, bg: [u8; 4]| -> ([u8; 4], [u8; 4]) {
        let behind = renderer
            .import_memory(
                &bg.repeat((SIZE * SIZE) as usize),
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("backdrop uploads");
        let shown = crate::gpu::texture(
            renderer,
            "bt2020_oklab_rim",
            (SIZE.cast_signed(), SIZE.cast_signed()),
        )
        .expect("target");
        let sz = f64::from(SIZE);
        let params = glass::Params {
            rimmed: 1.0,
            scale: 1.0,
            bezel: 14.0,
            bend: 0.0,
            refraction: 0.7,
            ..pane_params_in(
                (sz, sz).into(),
                (0.0, 0.0),
                (sz, sz),
                ([20.0; 4], 0.0),
                Contrast::Dark,
                0.7,
                1.0,
                true,
            )
        };
        crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
            .expect("draws");
        let mut at = |x: u32, y: u32| -> [u8; 4] {
            let px = renderer
                .read(
                    &shown,
                    Region {
                        x,
                        y,
                        width: 1,
                        height: 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads");
            [px[0], px[1], px[2], px[3]]
        };
        (at(SIZE / 2, 0), at(SIZE / 2, SIZE / 2))
    };

    let (sky_rim, sky_mid) = sample_rim(&mut renderer, [26, 72, 152, 255]);
    assert!(
        sky_rim[2] > sky_mid[2] + 15 && sky_rim[2] > sky_rim[0].saturating_add(35),
        "BT.2020 blue rim should glow cool blue: rim={sky_rim:?} mid={sky_mid:?}"
    );
    let (amber_rim, amber_mid) = sample_rim(&mut renderer, [152, 24, 4, 255]);
    assert!(
        amber_rim[0] > amber_mid[0] + 15 && amber_rim[0] > amber_rim[2].saturating_add(35),
        "BT.2020 amber rim should glow warm gold: rim={amber_rim:?} mid={amber_mid:?}"
    );
}
