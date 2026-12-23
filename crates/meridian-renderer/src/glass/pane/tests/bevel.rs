use super::super::*;
use super::{placed, renderer};
use meridian_vulkan::{Region, Renderer};

#[test]
fn flared_corners_reach_out_past_the_sides_and_round_none() {
    let flared = Placed {
        rect: Rectangle::new((100.0, 0.0).into(), (400.0, 32.0).into()),
        radii: [-12.0, -12.0, 12.0, 12.0],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    assert_eq!(
        flared.extent(),
        Rectangle::new((88.0, 0.0).into(), (424.0, 32.0).into())
    );
    assert_eq!(
        placed(400.0, 16.0, 1.0).extent(),
        placed(400.0, 16.0, 1.0).rect
    );
}

#[test]
fn the_inside_keeps_clear_of_the_corners_at_the_ends_of_each_side() {
    let shape = Placed {
        rect: Rectangle::new((10.5, 20.0).into(), (400.0, 300.0).into()),
        radii: [24.0, 24.0, 0.0, 0.0],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let inside = shape.inside(0.5, Bend::Inward, false).expect("an inside");
    // Rounded at the top, square below: in by the top corners at the
    // top and both sides, and by the band that bends, 20 deep, at the
    // bottom.
    assert_eq!(
        inside,
        Rectangle::new((36, 45).into(), (349, 254).into()),
        "{inside:?}"
    );
    // Bent outward, the band is 18 deep.
    assert_eq!(
        shape.inside(0.5, Bend::Outward, false),
        Some(Rectangle::new((36, 45).into(), (349, 256).into()))
    );
    let bar = Placed {
        rect: Rectangle::new((100.0, 0.0).into(), (400.0, 32.0).into()),
        radii: [-12.0, -12.0, 12.0, 12.0],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    // Flared at the top, its top corners are square, and its top edge
    // runs on into what is above and bends nothing.
    assert_eq!(
        bar.inside(0.5, Bend::Outward, false),
        Some(Rectangle::new((113, 1).into(), (374, 18).into()))
    );
    let small = placed(20.0, 16.0, 1.0);
    assert_eq!(small.inside(0.5, Bend::Inward, false), None);
    // Square corners still keep the band that bends out of the inside.
    assert_eq!(
        placed(400.0, 0.0, 1.0).inside(0.5, Bend::Inward, false),
        Some(Rectangle::new((21, 21).into(), (358, 358).into()))
    );
    // Glass that bends nothing and has no rim is all inside but the blended pixel.
    assert_eq!(
        placed(400.0, 0.0, 1.0).inside(0.0, Bend::Inward, false),
        Some(Rectangle::new((1, 1).into(), (398, 398).into()))
    );
    // Rimmed glass with no refraction keeps only the 5px optical rim band out of the inside.
    assert_eq!(
        placed(400.0, 0.0, 1.0).inside(0.0, Bend::Inward, true),
        Some(Rectangle::new((6, 6).into(), (388, 388).into()))
    );
    let scaled = Placed {
        scale: 2.0,
        ..placed(400.0, 0.0, 1.0)
    };
    assert_eq!(
        scaled.inside(0.0, Bend::Inward, true),
        Some(Rectangle::new((11, 11).into(), (378, 378).into()))
    );
}

fn assert_bevel(shape: &Placed, refraction: f32, bend: Bend, expected: (f64, f64)) {
    let bevel = shape.bevel(refraction, bend);
    assert!(
        (bevel.0 - expected.0).abs() < 1e-9 && (bevel.1 - expected.1).abs() < 1e-9,
        "{bevel:?} at {refraction} {bend:?}, not {expected:?}"
    );
}

#[test]
fn the_band_that_bends_inward_scales_with_the_shape_up_to_its_limit() {
    let pill = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), (200.0, 36.0).into()),
        radii: [18.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    assert_bevel(&pill, 1.0, Bend::Inward, (36.0 * 0.32, 36.0 * 1.10));
    assert_bevel(&pill, 0.5, Bend::Inward, (9.0, 36.0 * 0.4));
    let card = placed(400.0, 16.0, 1.0);
    assert_bevel(&card, 1.0, Bend::Inward, (28.0, 116.0));
    assert_bevel(&card, 0.5, Bend::Inward, (20.0, 40.0));
    assert_bevel(&card, 0.0, Bend::Inward, (20.0, 0.0));
}

#[test]
fn the_band_that_bends_outward_grows_with_the_glass_and_the_scale_up_to_a_limit() {
    let pill = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), (200.0, 36.0).into()),
        radii: [18.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    assert_bevel(&pill, 1.0, Bend::Outward, (36.0 * 0.30, 36.0 * 0.30 * 2.25));
    assert_bevel(&pill, 0.5, Bend::Outward, (9.0, 9.0 * 0.9));
    assert_bevel(&pill, 0.25, Bend::Outward, (9.0, 9.0 * 0.45));
    let doubled = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), (400.0, 72.0).into()),
        scale: 2.0,
        ..pill
    };
    assert_bevel(&doubled, 0.5, Bend::Outward, (18.0, 18.0 * 0.9));
    let card = placed(400.0, 16.0, 1.0);
    assert_bevel(&card, 1.0, Bend::Outward, (24.0, 24.0 * 2.25));
    assert_bevel(&card, 0.5, Bend::Outward, (18.0, 18.0 * 0.9));
    assert_bevel(&card, 0.0, Bend::Outward, (18.0, 0.0));
    assert!((placed(6.0, 0.0, 1.0).bevel(0.5, Bend::Outward).0 - 3.0).abs() < 1e-9);
}

#[test]
fn a_side_at_the_edge_of_the_display_or_by_a_flare_bends_nothing() {
    // Hung from the top: its top runs on into the edge, and its sides
    // into the flares beside them; only its bottom bends.
    let bar = Placed {
        rect: Rectangle::new((100.0, 0.0).into(), (400.0, 32.0).into()),
        radii: [-12.0, -12.0, 12.0, 12.0],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [true, false, false, false],
    };
    assert_eq!(bar.runs_on(), [true, true, false, true]);
    // Across all of the display, none of it bends.
    let across = Placed {
        at_edge: [true; 4],
        ..placed(400.0, 0.0, 1.0)
    };
    assert_eq!(across.runs_on(), [true; 4]);
    assert_eq!(
        across.inside(0.5, Bend::Inward, true),
        Some(Rectangle::new((1, 1).into(), (398, 398).into()))
    );
    // Fading out at its bottom, it runs on there.
    let fading = Placed {
        fade: 40.0,
        ..placed(400.0, 0.0, 1.0)
    };
    assert_eq!(fading.runs_on(), [false, false, true, false]);
}

#[test]
fn flares_at_both_corners_of_a_side_go_past_the_top_and_bottom() {
    // Hung from the left edge, its flares go along it, above and below.
    let dock = Placed {
        rect: Rectangle::new((0.0, 100.0).into(), (64.0, 400.0).into()),
        radii: [-12.0, 12.0, 12.0, -12.0],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false, false, false, true],
    };
    assert!(dock.upright());
    assert_eq!(
        dock.extent(),
        Rectangle::new((0.0, 88.0).into(), (64.0, 424.0).into())
    );
    assert_eq!(dock.runs_on(), [true, false, true, true]);
    // Hung from the top, they go along it, to the left and right.
    let bar = Placed {
        radii: [-12.0, -12.0, 12.0, 12.0],
        ..dock
    };
    assert!(!bar.upright());
}

fn across_the_left_edge(renderer: &mut Renderer, bend: Bend) -> Vec<[u8; 4]> {
    const SIZE: u32 = 128;
    let bytes: Vec<u8> = (0..SIZE)
        .flat_map(|_| (0..SIZE).flat_map(|x| [(x * 2) as u8, (x * 2) as u8, (x * 2) as u8, 255]))
        .collect();
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("the ramp uploads");
    let shown = crate::gpu::texture(renderer, "glass", (SIZE.cast_signed(), SIZE.cast_signed()))
        .expect("a target");
    let size = f64::from(SIZE);
    let (bezel, reach) = placed(size, 0.0, 1.0).bevel(1.0, bend);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: reach as f32,
        bends_outward: if bend == Bend::Outward { 1.0 } else { 0.0 },
        ..pane_params(
            (size, size).into(),
            (0.0, 0.0),
            (size, size),
            ([0.0; 4], 0.0),
            Contrast::None,
            0.0,
            1.0,
        )
    };
    crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
        .expect("the glass draws");
    let region = Region {
        x: 0,
        y: SIZE / 2,
        width: 40,
        height: 1,
    };
    let row = renderer
        .read(&shown, region)
        .and_then(|readback| readback.rgba())
        .expect("the glass reads back");
    row.chunks(4)
        .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
        .collect()
}

#[test]
fn outward_stays_in_order_and_inward_folds_the_bevel() {
    let mut renderer = renderer();
    let inward = across_the_left_edge(&mut renderer, Bend::Inward);
    let outward = across_the_left_edge(&mut renderer, Bend::Outward);
    // Outward stays strictly monotonic across every color channel.
    for channel in 0..3 {
        for (at, pair) in outward.windows(2).enumerate().skip(1) {
            assert!(
                pair[1][channel] >= pair[0][channel],
                "Outward: channel {channel} turns back at {at}: {outward:?}"
            );
        }
    }
    // Inward Snell fold pulls bright interior pixels out to the edge,
    // so the outer edge is brighter than the inner edge of the bevel.
    assert!(inward[1][1] > inward[15][1], "{inward:?}");
    assert!(inward[1][1] > outward[1][1], "{inward:?} {outward:?}");
    assert_eq!(inward[30], outward[30]);
}

fn assert_uniform_bevel_parity(
    renderer: &mut Renderer,
    label: &str,
    blur_tex: &Texture,
    sharp_tex: &Texture,
    white: f32,
    size: u32,
) {
    let size_f = f64::from(size);
    let (bezel, bend) = placed(size_f, 0.0, 1.0).bevel(1.0, Bend::Inward);
    let shown_sharp = crate::gpu::texture(
        renderer,
        "bevel_parity_sharp",
        (size.cast_signed(), size.cast_signed()),
    )
    .expect("target sharp");
    let shown_blur = crate::gpu::texture(
        renderer,
        "bevel_parity_blur",
        (size.cast_signed(), size.cast_signed()),
    )
    .expect("target blur");
    let shown_inside = crate::gpu::texture(
        renderer,
        "bevel_parity_inside",
        (size.cast_signed(), size.cast_signed()),
    )
    .expect("target inside");

    for contrast in [Contrast::Dark, Contrast::Light] {
        for clarity in [0.0f32, 0.5, 1.0] {
            let params = glass::Params {
                bezel: bezel as f32,
                bend: bend as f32,
                rimmed: 0.0,
                refraction: 1.0,
                ..pane_params(
                    (size_f, size_f).into(),
                    (0.0, 0.0),
                    (size_f, size_f),
                    ([0.0; 4], 0.0),
                    contrast,
                    clarity,
                    white,
                )
            };
            crate::scene::pass_dual(
                renderer,
                &glass_sharp::SHADER,
                &params,
                blur_tex,
                sharp_tex,
                &shown_sharp,
            )
            .expect("glass_sharp pass");
            crate::scene::pass(
                renderer,
                &glass::SHADER,
                &params,
                Some(blur_tex),
                &shown_blur,
            )
            .expect("glass pass");
            crate::scene::pass(
                renderer,
                &glass_inside::SHADER,
                &params,
                Some(blur_tex),
                &shown_inside,
            )
            .expect("glass_inside pass");
            let split = bezel.ceil() as usize;
            let region = Region {
                x: 0,
                y: size / 2,
                width: (split + 8).min(size as usize) as u32,
                height: 1,
            };
            let row_s = renderer
                .read(&shown_sharp, region)
                .and_then(|r| r.rgba())
                .expect("read sharp");
            let row_b = renderer
                .read(&shown_blur, region)
                .and_then(|r| r.rgba())
                .expect("read blur");
            let row_i = renderer
                .read(&shown_inside, region)
                .and_then(|r| r.rgba())
                .expect("read inside");
            for x in [1usize, 5, 10, split - 2, split, split + 1, split + 4] {
                let s = &row_s[x * 4..x * 4 + 3];
                let b = &row_b[x * 4..x * 4 + 3];
                let i = &row_i[x * 4..x * 4 + 3];
                for ch in 0..3 {
                    assert!(
                        s[ch].abs_diff(b[ch]) <= 2,
                        "{label} {contrast:?} c={clarity} x={x} ch={ch}: sharp={s:?} blur={b:?}"
                    );
                    if x >= split {
                        assert!(
                            s[ch].abs_diff(i[ch]) <= 1,
                            "{label} {contrast:?} c={clarity} x={x} ch={ch}: sharp={s:?} inside={i:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn sharp_bevel_color_space_matches_blur_in_sdr_and_hdr_without_seam() {
    use crate::glass::chain::Chain;

    const SIZE: u32 = 128;
    let mut renderer = renderer();
    let whole = Rectangle::from_size((SIZE.cast_signed(), SIZE.cast_signed()).into());

    let sdr_sharp = renderer
        .import_memory(
            &[180u8, 96, 210, 255].repeat((SIZE * SIZE) as usize),
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("sdr sharp");
    let mut sdr_chain = Chain::new(&mut renderer, whole.size, 3, 1.0, true).expect("sdr chain");
    sdr_chain
        .blur(&mut renderer, &sdr_sharp, &[whole])
        .expect("sdr blur");

    let hdr_texel: Vec<u8> = [0x3800u16, 0x3400, 0x3600, 0x3c00]
        .iter()
        .flat_map(|h| h.to_le_bytes())
        .collect();
    let hdr_sharp = renderer
        .import_memory(
            &hdr_texel.repeat((SIZE * SIZE) as usize),
            u32::from_le_bytes(*b"AB4H"),
            (SIZE, SIZE),
            SIZE as usize * 8,
            false,
        )
        .expect("hdr sharp");
    let mut hdr_chain = Chain::new(&mut renderer, whole.size, 3, 1.0, true).expect("hdr chain");
    hdr_chain
        .blur(&mut renderer, &hdr_sharp, &[whole])
        .expect("hdr blur");

    for (label, blur_tex, sharp_tex, white) in [
        ("sdr", sdr_chain.blurred(), &sdr_sharp, 1.0f32),
        ("hdr-rec709", hdr_chain.blurred(), &hdr_sharp, 0.25),
        ("hdr-bt2020", hdr_chain.blurred(), &hdr_sharp, -0.25),
    ] {
        assert_uniform_bevel_parity(&mut renderer, label, blur_tex, sharp_tex, white, SIZE);
    }
}

fn row_edge_energy(renderer: &mut Renderer, tex: &Texture, y: u32) -> u32 {
    let row = renderer
        .read(
            tex,
            Region {
                x: 30,
                y,
                width: 100,
                height: 1,
            },
        )
        .and_then(|r| r.rgba())
        .expect("read row");
    row.as_chunks::<4>()
        .0
        .windows(2)
        .map(|pair| {
            u32::from(pair[0][0].abs_diff(pair[1][0]))
                + u32::from(pair[0][1].abs_diff(pair[1][1]))
                + u32::from(pair[0][2].abs_diff(pair[1][2]))
        })
        .sum()
}

fn vertical_stripes(renderer: &mut Renderer, width: u32) -> Texture {
    let mut bytes = Vec::with_capacity((width * width * 4) as usize);
    for _y in 0..width {
        for x in 0..width {
            let color = match (x / 10) % 4 {
                0 => [235u8, 45, 35, 255],
                1 => [20, 22, 30, 255],
                2 => [30, 120, 245, 255],
                _ => [245, 245, 248, 255],
            };
            bytes.extend_from_slice(&color);
        }
    }
    renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (width, width),
            width as usize * 4,
            false,
        )
        .expect("stripes upload")
}

#[test]
fn sharp_bevel_preserves_stripe_contrast_and_matches_inside_at_split_boundary() {
    use crate::glass::chain::Chain;

    const WIDTH: u32 = 160;
    let mut renderer = renderer();
    let extent = (WIDTH.cast_signed(), WIDTH.cast_signed());
    let whole = Rectangle::from_size(extent.into());
    let sharp = vertical_stripes(&mut renderer, WIDTH);
    let mut chain = Chain::new(&mut renderer, whole.size, 4, 1.0, false).expect("blur chain");
    chain.blur(&mut renderer, &sharp, &[whole]).expect("blur");

    let dim = f64::from(WIDTH);
    let (bezel, bend) = placed(dim, 0.0, 1.0).bevel(0.8, Bend::Inward);
    let target_dual = crate::gpu::texture(&mut renderer, "dual_stripes", extent).expect("dual");
    let target_blur = crate::gpu::texture(&mut renderer, "blur_stripes", extent).expect("blur");
    let target_inside =
        crate::gpu::texture(&mut renderer, "inside_stripes", extent).expect("inside");
    let seam_region = Region {
        x: 30,
        y: bezel.ceil() as u32,
        width: 100,
        height: 2,
    };

    for (clarity, min_ratio, min_gain) in [(0.80_f32, 1u32, 80u32), (1.0, 2, 200)] {
        let params = glass::Params {
            bezel: bezel as f32,
            bend: bend as f32,
            rimmed: 0.0,
            refraction: 0.8,
            ..pane_params(
                (dim, dim).into(),
                (0.0, 0.0),
                (dim, dim),
                ([0.0; 4], 0.0),
                Contrast::Dark,
                clarity,
                1.0,
            )
        };
        crate::scene::pass_dual(
            &mut renderer,
            &glass_sharp::SHADER,
            &params,
            chain.blurred(),
            &sharp,
            &target_dual,
        )
        .expect("dual pass");
        crate::scene::pass(
            &mut renderer,
            &glass::SHADER,
            &params,
            Some(chain.blurred()),
            &target_blur,
        )
        .expect("blur pass");
        crate::scene::pass(
            &mut renderer,
            &glass_inside::SHADER,
            &params,
            Some(chain.blurred()),
            &target_inside,
        )
        .expect("inside pass");

        let dual_bevel = row_edge_energy(&mut renderer, &target_dual, 3);
        let blur_bevel = row_edge_energy(&mut renderer, &target_blur, 3);
        let dual_interior = row_edge_energy(&mut renderer, &target_dual, 40);
        assert!(
            dual_bevel > blur_bevel * min_ratio + min_gain
                && dual_bevel > dual_interior * min_ratio + min_gain,
            "clarity={clarity} sharp bevel must preserve crisper stripe edges: dual={dual_bevel}, blur={blur_bevel}, interior={dual_interior}"
        );

        let seam_dual = renderer
            .read(&target_dual, seam_region)
            .and_then(|r| r.rgba())
            .expect("seam dual");
        let seam_inside = renderer
            .read(&target_inside, seam_region)
            .and_then(|r| r.rgba())
            .expect("seam inside");
        let max_diff = seam_dual
            .iter()
            .zip(&seam_inside)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(
            max_diff <= 1,
            "clarity={clarity} glass_sharp must match glass_inside seamlessly at depth == bezel: max diff {max_diff}"
        );
    }
}

#[test]
fn sharp_bevel_glides_smoothly_over_thin_scrolling_strokes_without_lip_jumps() {
    use crate::glass::chain::Chain;

    const SIZE: u32 = 128;
    let mut renderer = renderer();
    let extent = (SIZE.cast_signed(), SIZE.cast_signed());
    let whole = Rectangle::from_size(extent.into());
    let dim = f64::from(SIZE);
    let (bezel, bend) = placed(dim, 0.0, 1.0).bevel(0.8, Bend::Inward);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        rimmed: 0.0,
        refraction: 0.8,
        ..pane_params(
            (dim, dim).into(),
            (0.0, 0.0),
            (dim, dim),
            ([0.0; 4], 0.0),
            Contrast::Dark,
            0.85,
            1.0,
        )
    };
    let target = crate::gpu::texture(&mut renderer, "bevel_scroll", extent).expect("target");
    let band_h = bezel.ceil() as u32;
    let mut prev_col: Option<Vec<u8>> = None;
    let mut max_step = 0u8;
    for row_y in 20..56u32 {
        let mut bytes = vec![0u8; (SIZE * SIZE * 4) as usize];
        for px in bytes.as_chunks_mut::<4>().0 {
            px[0] = 16;
            px[1] = 18;
            px[2] = 24;
            px[3] = 255;
        }
        // 2 px bright horizontal text stroke scrolling 1 px per frame across the top bevel.
        for y in row_y..row_y + 2 {
            for x in 0..SIZE {
                let at = ((y * SIZE + x) * 4) as usize;
                bytes[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let sharp = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("stroke uploads");
        let mut chain = Chain::new(&mut renderer, whole.size, 3, 0.656, true).expect("chain");
        chain.blur(&mut renderer, &sharp, &[whole]).expect("blur");
        crate::scene::pass_dual(
            &mut renderer,
            &glass_sharp::SHADER,
            &params,
            chain.blurred(),
            &sharp,
            &target,
        )
        .expect("glass_sharp pass");
        let col = renderer
            .read(
                &target,
                Region {
                    x: SIZE / 2,
                    y: 1,
                    width: 1,
                    height: band_h - 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("read bevel column");
        if let Some(prev) = &prev_col {
            for (a, b) in col.as_chunks::<4>().0.iter().zip(prev.as_chunks::<4>().0) {
                max_step = max_step.max(a[1].abs_diff(b[1]));
            }
        }
        prev_col = Some(col);
    }
    assert!(
        max_step <= 32,
        "thin 2 px stroke jumped by {max_step}/255 in a single 1 px scroll step across glass_sharp bevel"
    );
}

#[test]
fn frosted_clarity_emits_single_texture_glass_and_clear_emits_sharp_bevel() {
    let mut renderer = renderer();
    let blur = crate::gpu::texture(&mut renderer, "c_blur_tex", (200, 200)).expect("blur");
    let sharp = crate::gpu::texture(&mut renderer, "c_sharp_tex", (200, 200)).expect("sharp");
    let make_pane = |clarity: f32| {
        Pane {
            id: Id::new(),
            inside_id: Id::new(),
            blur: blur.clone(),
            history: Rc::new(History::default()),
            area: Rectangle::from_size((200, 200).into()),
            shape: placed(200.0, 16.0, 1.0),
            contrast: Contrast::Dark,
            clarity,
            refraction: 0.8,
            bend: Bend::Inward,
            white: 1.0,
            rimmed: true,
            lens: false,
            clip: None,
            normalize_alpha: false,
            behind: None,
        }
        .elements_with_sharp(Some((sharp.clone(), Rc::new(History::default()))))
    };

    for clarity in [0.0_f32, 0.25, 0.50, 0.60] {
        let els = make_pane(clarity);
        assert!(
            matches!(
                els[0].draw,
                Draw::Effect {
                    shader,
                    input: Input::Texture(_),
                    ..
                } if shader.name == glass::SHADER.name
            ),
            "clarity={clarity} must emit single-texture glass without glass_sharp"
        );
    }
    for clarity in [0.61_f32, 0.80, 1.0] {
        let els = make_pane(clarity);
        assert!(
            matches!(
                els[0].draw,
                Draw::Effect {
                    shader,
                    input: Input::DualTexture { .. },
                    ..
                } if shader.name == glass_sharp::SHADER.name
            ),
            "clarity={clarity} must emit dual-texture glass_sharp"
        );
    }
}

#[test]
fn frosted_clarity_shader_has_zero_sharp_bevel_leak_and_clear_stays_seamless() {
    use crate::glass::chain::Chain;

    const WIDTH: u32 = 160;
    let mut renderer = renderer();
    let extent = (WIDTH.cast_signed(), WIDTH.cast_signed());
    let whole = Rectangle::from_size(extent.into());
    let sharp = vertical_stripes(&mut renderer, WIDTH);
    let mut chain = Chain::new(&mut renderer, whole.size, 4, 1.0, false).expect("blur chain");
    chain.blur(&mut renderer, &sharp, &[whole]).expect("blur");

    let dim = f64::from(WIDTH);
    let (bezel, bend) = placed(dim, 0.0, 1.0).bevel(0.8, Bend::Inward);
    let target_dual = crate::gpu::texture(&mut renderer, "c_dual", extent).expect("dual");
    let target_other = crate::gpu::texture(&mut renderer, "c_other", extent).expect("other");
    let params_at = |clarity: f32| glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        rimmed: 0.0,
        refraction: 0.8,
        ..pane_params(
            (dim, dim).into(),
            (0.0, 0.0),
            (dim, dim),
            ([0.0; 4], 0.0),
            Contrast::Dark,
            clarity,
            1.0,
        )
    };
    let compare = |renderer: &mut Renderer,
                   clarity: f32,
                   other: &'static meridian_vulkan::Shader,
                   region: Region| {
        let p = params_at(clarity);
        crate::scene::pass_dual(
            renderer,
            &glass_sharp::SHADER,
            &p,
            chain.blurred(),
            &sharp,
            &target_dual,
        )
        .expect("dual");
        crate::scene::pass(renderer, other, &p, Some(chain.blurred()), &target_other)
            .expect("other");
        let a = renderer
            .read(&target_dual, region)
            .and_then(|r| r.rgba())
            .expect("read dual");
        let b = renderer
            .read(&target_other, region)
            .and_then(|r| r.rgba())
            .expect("read other");
        a.iter()
            .zip(&b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0)
    };

    let bevel_band = Region {
        x: 30,
        y: 1,
        width: 100,
        height: bezel.ceil() as u32,
    };
    for clarity in [0.25_f32, 0.50, 0.60] {
        let leak = compare(&mut renderer, clarity, &glass::SHADER, bevel_band);
        assert!(
            leak <= 1,
            "clarity={clarity} leaked sharp stripes into bevel (max diff {leak})"
        );
    }

    let seam_region = Region {
        x: 30,
        y: bezel.ceil() as u32,
        width: 100,
        height: 2,
    };
    for clarity in [0.61_f32, 0.80, 1.0] {
        let seam_diff = compare(&mut renderer, clarity, &glass_inside::SHADER, seam_region);
        assert!(
            seam_diff <= 1,
            "clarity={clarity} glass_sharp must match glass_inside at depth == bezel (diff {seam_diff})"
        );
    }
}
