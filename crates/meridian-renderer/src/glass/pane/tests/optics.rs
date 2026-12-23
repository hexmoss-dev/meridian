use super::super::*;
use super::{placed, renderer};
use meridian_vulkan::{Region, Renderer};

#[test]
fn optical_rim_lights_the_top_darkens_the_outer_side_and_stops_on_attached_edges() {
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
                ([16.0; 4], 0.0),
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
        (at(64, 0), at(0, 64), at(64, 64))
    };
    let (top, edge, center) = draw([0.0; 4], Contrast::Dark);
    assert!(
        top[1] > center[1] + 10 && top[1] > edge[1] + 8,
        "top rim should catch specular light: top={top:?}, edge={edge:?}, center={center:?}"
    );
    let (_, light_outer, light_center) = draw([0.0; 4], Contrast::Light);
    assert!(
        light_outer[1] < light_center[1],
        "light glass outer grazing bevel should separate cleanly: outer={light_outer:?}, center={light_center:?}"
    );
    let (attached_top, _, attached_center) = draw([1.0, 0.0, 0.0, 0.0], Contrast::Dark);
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
            ([0.0; 4], 0.0),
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
                width: 40,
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
    assert!(
        px(1)[0] > px(1)[2],
        "clear lens bevel should show subtle prismatic dispersion: x1={:?}",
        px(1)
    );
    assert_eq!(px(30)[0], px(30)[2]);
    assert!(px(30)[1].abs_diff(60) <= 1, "x30={:?}", px(30));
}

#[test]
fn optical_rim_scales_specular_width_with_object_size() {
    let mut renderer = renderer();
    let measure_top_profile = |renderer: &mut Renderer, side: u32, radius: f64| -> Vec<u8> {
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
        let col = renderer
            .read(
                &shown,
                Region {
                    x: side / 2,
                    y: 0,
                    width: 1,
                    height: 6,
                },
            )
            .and_then(|r| r.rgba())
            .expect("reads");
        col.chunks(4).map(|px| px[1]).collect()
    };
    let small = measure_top_profile(&mut renderer, 32, 16.0);
    let large = measure_top_profile(&mut renderer, 240, 24.0);
    // Large card's specular rim extends cleanly into pixel 1-2 whereas a compact 32px pill stays razor-thin.
    let small_lift = small[1].saturating_sub(small[5]);
    let large_lift = large[1].saturating_sub(large[5]);
    assert!(
        large_lift > small_lift + 10,
        "large glass surface should have a richer rim than a small pill: small={small:?} (lift {small_lift}), large={large:?} (lift {large_lift})"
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
        let col = renderer
            .read(
                &shown,
                Region {
                    x: side / 2,
                    y: 0,
                    width: 1,
                    height: 16,
                },
            )
            .and_then(|r| r.rgba())
            .expect("reads");
        let peak = col.chunks(4).take(4).map(|p| p[1]).max().unwrap_or(0);
        let lip_shoulder = col[2 * 4 + 1];
        let inner = col[15 * 4 + 1];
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
        clear_curved > balanced + 45 && balanced > frosted_flat + 10,
        "rim specular should ramp from calm frosted/balanced to luminous crystal: c0r0={frosted_flat}, c50r50={balanced}, c100r100={clear_curved}"
    );
    assert!(
        clear_flat > frosted_flat + 8,
        "clarity must modulate rim specular: c0r0={frosted_flat}, c100r0={clear_flat}"
    );
    assert!(
        frosted_curved > frosted_flat + 6,
        "refraction must modulate rim specular: c0r0={frosted_flat}, c0r100={frosted_curved}"
    );
    assert!(
        balanced < 105,
        "default 50%/50% rim lift should stay refined instead of harsh white: lift={balanced}"
    );
    assert!(
        curved_shoulder > clear_flat_shoulder + 2 && flat_shoulder <= 2,
        "curved bevel Fresnel should roll smoothly past the 1 px hairline while r=0 stays flat: c100r100={curved_shoulder}, c100r0={clear_flat_shoulder}, c0r0={flat_shoulder}"
    );
}

#[test]
fn pane_uses_dual_texture_only_for_refracted_frosted_rim() {
    let mut renderer = renderer();
    let blur = crate::gpu::texture(&mut renderer, "blur", (200, 200)).expect("blur");
    let sharp = crate::gpu::texture(&mut renderer, "sharp", (200, 200)).expect("sharp");
    let make_pane = |clarity: f32, refraction: f32, lens: bool| {
        Pane {
            id: Id::new(),
            inside_id: Id::new(),
            blur: blur.clone(),
            history: Rc::new(History::default()),
            area: Rectangle::from_size((200, 200).into()),
            shape: placed(200.0, 16.0, 1.0),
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
        .elements_with_sharp(Some((sharp.clone(), Rc::new(History::default()))))
    };

    let dual = make_pane(0.8, 0.5, false);
    assert_eq!(dual.len(), 2);
    assert!(matches!(
        dual[0].draw,
        Draw::Effect {
            shader,
            input: Input::DualTexture { .. },
            ..
        } if shader.name == glass_sharp::SHADER.name
    ));
    assert!(matches!(
        dual[1].draw,
        Draw::Effect {
            shader,
            input: Input::Texture(_),
            ..
        } if shader.name == glass_inside::SHADER.name
    ));

    let frosted_default = make_pane(0.5, 0.5, false);
    assert!(matches!(
        frosted_default[0].draw,
        Draw::Effect {
            shader,
            input: Input::Texture(_),
            ..
        } if shader.name == glass::SHADER.name
    ));

    let clear_lens = make_pane(0.8, 0.5, true);
    assert!(matches!(
        clear_lens[0].draw,
        Draw::Effect {
            shader,
            input: Input::Texture(_),
            ..
        } if shader.name == glass::SHADER.name
    ));

    let calm = make_pane(0.8, 0.0, false);
    assert!(matches!(
        calm[0].draw,
        Draw::Effect {
            shader,
            input: Input::Texture(_),
            ..
        } if shader.name == glass::SHADER.name
    ));
}
