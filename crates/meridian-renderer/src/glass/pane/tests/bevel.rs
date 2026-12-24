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
    // Rounded at the top, square below: in by the bevel (28 inward, 24 outward)
    // and top corners (24) plus 1 px AA.
    assert_eq!(
        inside,
        Rectangle::new((40, 49).into(), (341, 242).into()),
        "{inside:?}"
    );
    // Bent outward, the band is 24 deep.
    assert_eq!(
        shape.inside(0.5, Bend::Outward, false),
        Some(Rectangle::new((36, 45).into(), (349, 250).into()))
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
        Some(Rectangle::new((29, 29).into(), (342, 342).into()))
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
    let c50 = 0.5_f64.powf(0.55);
    let c25 = 0.25_f64.powf(0.55);
    assert_bevel(&pill, 1.0, Bend::Inward, (36.0 * 0.40, 36.0 * 0.40 * 3.8));
    assert_bevel(
        &pill,
        0.5,
        Bend::Inward,
        (36.0 * 0.35, 36.0 * 0.35 * 3.2 * c50),
    );
    assert_bevel(
        &pill,
        0.25,
        Bend::Inward,
        (36.0 * 0.35, 36.0 * 0.35 * 3.2 * c25),
    );
    let card = placed(400.0, 16.0, 1.0);
    assert_bevel(&card, 1.0, Bend::Inward, (34.0, 112.0));
    assert_bevel(&card, 0.5, Bend::Inward, (28.0, 28.0 * 3.2 * c50));
    assert_bevel(&card, 0.0, Bend::Inward, (28.0, 0.0));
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
    let c50 = 0.5_f64.powf(0.55);
    let c25 = 0.25_f64.powf(0.55);
    assert_bevel(&pill, 1.0, Bend::Outward, (36.0 * 0.38, 36.0 * 0.38 * 2.25));
    assert_bevel(
        &pill,
        0.5,
        Bend::Outward,
        (36.0 * 0.33, 36.0 * 0.33 * 1.8 * c50),
    );
    assert_bevel(
        &pill,
        0.25,
        Bend::Outward,
        (36.0 * 0.33, 36.0 * 0.33 * 1.8 * c25),
    );
    let doubled = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), (400.0, 72.0).into()),
        scale: 2.0,
        ..pill
    };
    assert_bevel(
        &doubled,
        0.5,
        Bend::Outward,
        (72.0 * 0.33, 72.0 * 0.33 * 1.8 * c50),
    );
    let card = placed(400.0, 16.0, 1.0);
    assert_bevel(&card, 1.0, Bend::Outward, (30.0, 30.0 * 2.25));
    assert_bevel(&card, 0.5, Bend::Outward, (24.0, 24.0 * 1.8 * c50));
    assert_bevel(&card, 0.0, Bend::Outward, (24.0, 0.0));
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
fn inward_sample_margin_tracks_rounded_sides_and_clamps_square_free_corners() {
    let top_bar = Placed {
        rect: Rectangle::new((14.0, 7.0).into(), (2852.0, 74.0).into()),
        radii: [37.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.75,
        at_edge: [false; 4],
    };
    assert_eq!(top_bar.inward_sample_margin(0.5), [10, 10, 10, 10]);
    assert_eq!(top_bar.inward_sample_margin(0.0), [0, 0, 0, 0]);

    let dock = Placed {
        rect: Rectangle::new((640.0, 1615.0).into(), (1600.0, 172.0).into()),
        radii: [42.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.75,
        at_edge: [false; 4],
    };
    assert_eq!(dock.inward_sample_margin(0.5), [20, 20, 20, 20]);

    let square_free = placed(400.0, 0.0, 1.0);
    assert_eq!(square_free.inward_sample_margin(0.5), [0, 0, 0, 0]);

    let attached_top = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), (2880.0, 74.0).into()),
        radii: [0.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.75,
        at_edge: [true, true, false, true],
    };
    assert_eq!(attached_top.inward_sample_margin(0.5), [0, 0, 10, 0]);

    let fading = Placed {
        opacity: 0.5,
        ..dock
    };
    assert_eq!(fading.inward_sample_margin(0.5), [0, 0, 0, 0]);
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
    white: f32,
    size: u32,
) {
    let size_f = f64::from(size);
    let (bezel, bend) = placed(size_f, 0.0, 1.0).bevel(1.0, Bend::Inward);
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
            let row_b = renderer
                .read(&shown_blur, region)
                .and_then(|r| r.rgba())
                .expect("read blur");
            let row_i = renderer
                .read(&shown_inside, region)
                .and_then(|r| r.rgba())
                .expect("read inside");
            for x in [split, split + 1, split + 4] {
                let b = &row_b[x * 4..x * 4 + 3];
                let i = &row_i[x * 4..x * 4 + 3];
                for ch in 0..3 {
                    assert!(
                        b[ch].abs_diff(i[ch]) <= 1,
                        "{label} {contrast:?} c={clarity} x={x} ch={ch}: glass={b:?} inside={i:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn bevel_color_space_matches_inside_in_sdr_and_hdr_without_seam() {
    use crate::glass::chain::Chain;

    const SIZE: u32 = 128;
    let mut renderer = renderer();
    let whole = Rectangle::from_size((SIZE.cast_signed(), SIZE.cast_signed()).into());

    let sdr_src = renderer
        .import_memory(
            &[180u8, 96, 210, 255].repeat((SIZE * SIZE) as usize),
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("sdr src");
    let mut sdr_chain = Chain::new(&mut renderer, whole.size, 3, 1.0, true).expect("sdr chain");
    sdr_chain
        .blur(&mut renderer, &sdr_src, &[whole])
        .expect("sdr blur");

    let hdr_texel: Vec<u8> = [0x3800u16, 0x3400, 0x3600, 0x3c00]
        .iter()
        .flat_map(|h| h.to_le_bytes())
        .collect();
    let hdr_src = renderer
        .import_memory(
            &hdr_texel.repeat((SIZE * SIZE) as usize),
            u32::from_le_bytes(*b"AB4H"),
            (SIZE, SIZE),
            SIZE as usize * 8,
            false,
        )
        .expect("hdr src");
    let mut hdr_chain = Chain::new(&mut renderer, whole.size, 3, 1.0, true).expect("hdr chain");
    hdr_chain
        .blur(&mut renderer, &hdr_src, &[whole])
        .expect("hdr blur");

    for (label, blur_tex, white) in [
        ("sdr", sdr_chain.blurred(), 1.0f32),
        ("hdr-rec709", hdr_chain.blurred(), 0.25),
        ("hdr-bt2020", hdr_chain.blurred(), -0.25),
    ] {
        assert_uniform_bevel_parity(&mut renderer, label, blur_tex, white, SIZE);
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
fn single_texture_bevel_preserves_stripe_clarity_and_matches_inside_at_split_boundary() {
    use crate::glass::chain::Chain;

    const WIDTH: u32 = 160;
    let mut renderer = renderer();
    let extent = (WIDTH.cast_signed(), WIDTH.cast_signed());
    let whole = Rectangle::from_size(extent.into());
    let stripes = vertical_stripes(&mut renderer, WIDTH);

    let dim = f64::from(WIDTH);
    let (bezel, bend) = placed(dim, 0.0, 1.0).bevel(0.8, Bend::Inward);
    let target_glass = crate::gpu::texture(&mut renderer, "glass_stripes", extent).expect("glass");
    let target_inside =
        crate::gpu::texture(&mut renderer, "inside_stripes", extent).expect("inside");
    let seam_region = Region {
        x: 30,
        y: bezel.ceil() as u32,
        width: 100,
        height: 2,
    };

    let mut energies = Vec::new();
    for clarity in [0.0_f32, 0.50, 0.80, 1.0] {
        let (halvings, spread) = crate::glass::thinned(4, f64::from(clarity), 1.0);
        let mut chain =
            Chain::new(&mut renderer, whole.size, halvings, spread, halvings < 4).expect("chain");
        chain.blur(&mut renderer, &stripes, &[whole]).expect("blur");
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
        crate::scene::pass(
            &mut renderer,
            &glass::SHADER,
            &params,
            Some(chain.blurred()),
            &target_glass,
        )
        .expect("glass pass");
        crate::scene::pass(
            &mut renderer,
            &glass_inside::SHADER,
            &params,
            Some(chain.blurred()),
            &target_inside,
        )
        .expect("inside pass");

        energies.push(row_edge_energy(&mut renderer, &target_glass, 3));

        let seam_glass = renderer
            .read(&target_glass, seam_region)
            .and_then(|r| r.rgba())
            .expect("seam glass");
        let seam_inside = renderer
            .read(&target_inside, seam_region)
            .and_then(|r| r.rgba())
            .expect("seam inside");
        let max_diff = seam_glass
            .iter()
            .zip(&seam_inside)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(
            max_diff <= 1,
            "clarity={clarity} glass must match glass_inside seamlessly at depth == bezel: max diff {max_diff}"
        );
    }
    assert!(
        energies[1] > energies[0] && energies[2] > energies[1] && energies[3] > energies[2],
        "stripe edge detail should increase smoothly with clarity: {energies:?}"
    );
}

fn horizontal_stroke_bytes(size: u32, row_y: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; (size * size * 4) as usize];
    for px in bytes.as_chunks_mut::<4>().0 {
        *px = [16, 18, 24, 255];
    }
    for y in row_y..row_y + 2 {
        for x in 0..size {
            let at = ((y * size + x) * 4) as usize;
            bytes[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }
    bytes
}

#[test]
fn bevel_radial_aa_glides_smoothly_over_thin_scrolling_strokes() {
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
    let sample_h = band_h + 16;
    let mut prev_col: Option<Vec<u8>> = None;
    let (mut lip_max_step, mut bevel_max_step, mut interior_max_step) = (0u8, 0u8, 0u8);
    let (halvings, spread) = crate::glass::thinned(3, 0.85, 1.0);
    for row_y in 20..56u32 {
        let bytes = horizontal_stroke_bytes(SIZE, row_y);
        let src = renderer
            .import_memory(
                &bytes,
                u32::from_le_bytes(*b"AB24"),
                (SIZE, SIZE),
                SIZE as usize * 4,
                false,
            )
            .expect("stroke uploads");
        let mut chain =
            Chain::new(&mut renderer, whole.size, halvings, spread, halvings < 4).expect("chain");
        chain.blur(&mut renderer, &src, &[whole]).expect("blur");
        crate::scene::pass(
            &mut renderer,
            &glass::SHADER,
            &params,
            Some(chain.blurred()),
            &target,
        )
        .expect("glass pass");
        let col = renderer
            .read(
                &target,
                Region {
                    x: SIZE / 2,
                    y: 1,
                    width: 1,
                    height: sample_h - 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("read bevel column");
        if let Some(prev) = &prev_col {
            for (idx, (a, b)) in col
                .as_chunks::<4>()
                .0
                .iter()
                .zip(prev.as_chunks::<4>().0)
                .enumerate()
            {
                let y = idx as u32 + 1;
                let step = a[1].abs_diff(b[1]);
                if y < 4 {
                    lip_max_step = lip_max_step.max(step);
                }
                if y < band_h {
                    bevel_max_step = bevel_max_step.max(step);
                } else if y >= band_h + 2 {
                    interior_max_step = interior_max_step.max(step);
                }
            }
        }
        prev_col = Some(col);
    }
    assert!(
        lip_max_step <= 48 && lip_max_step + 5 <= interior_max_step,
        "2-tap radial AA should smooth outer steep bevel below unbent interior: lip={lip_max_step}, interior={interior_max_step}"
    );
    assert!(
        bevel_max_step <= interior_max_step + 5,
        "thin 2 px stroke spiked in bevel above unbent interior: bevel={bevel_max_step}, interior={interior_max_step}"
    );
}

#[test]
fn pane_always_emits_single_texture_glass_across_clarity_range() {
    let mut renderer = renderer();
    let blur = crate::gpu::texture(&mut renderer, "c_blur_tex", (200, 200)).expect("blur");
    for clarity in [0.0_f32, 0.25, 0.50, 0.60, 0.80, 1.0] {
        let els = Pane {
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
        .elements();
        assert!(
            matches!(
                els[0].draw,
                Draw::Effect {
                    shader,
                    input: Input::Texture(_),
                    ..
                } if shader.name == glass::SHADER.name
            ),
            "clarity={clarity} must emit single-texture glass"
        );
    }
}

#[test]
fn steep_meniscus_and_slab_magnification_match_inside_seamlessly_across_optics() {
    const WIDTH: u32 = 160;
    let mut renderer = renderer();
    let extent = (WIDTH.cast_signed(), WIDTH.cast_signed());
    let stripes = vertical_stripes(&mut renderer, WIDTH);
    let dim = f64::from(WIDTH);
    let target_glass = crate::gpu::texture(&mut renderer, "m_glass", extent).expect("glass");
    let target_inside = crate::gpu::texture(&mut renderer, "m_inside", extent).expect("inside");

    for refraction in [0.0_f32, 0.5, 1.0] {
        let (bezel, bend) = placed(dim, 0.0, 1.0).bevel(refraction, Bend::Inward);
        let seam_region = Region {
            x: 30,
            y: bezel.ceil() as u32,
            width: 100,
            height: 2,
        };
        for clarity in [0.0_f32, 0.5, 1.0] {
            let params = glass::Params {
                bezel: bezel as f32,
                bend: bend as f32,
                rimmed: 0.0,
                refraction,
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
            crate::scene::pass(
                &mut renderer,
                &glass::SHADER,
                &params,
                Some(&stripes),
                &target_glass,
            )
            .expect("glass");
            crate::scene::pass(
                &mut renderer,
                &glass_inside::SHADER,
                &params,
                Some(&stripes),
                &target_inside,
            )
            .expect("inside");
            let a = renderer
                .read(&target_glass, seam_region)
                .and_then(|r| r.rgba())
                .expect("read glass");
            let b = renderer
                .read(&target_inside, seam_region)
                .and_then(|r| r.rgba())
                .expect("read inside");
            let seam_diff = a
                .iter()
                .zip(&b)
                .map(|(x, y)| x.abs_diff(*y))
                .max()
                .unwrap_or(0);
            assert!(
                seam_diff <= 1,
                "refraction={refraction} clarity={clarity} glass must match glass_inside at depth == bezel (diff {seam_diff})"
            );
        }
    }
}

fn render_step_inside(
    renderer: &mut Renderer,
    behind: &Texture,
    shown: &Texture,
    size: u32,
    lens: bool,
    refraction: f32,
) -> Vec<u8> {
    let dim = f64::from(size);
    let params = glass::Params {
        lens: if lens { 1.0 } else { 0.0 },
        refraction,
        ..pane_params(
            (dim, dim).into(),
            (0.0, 0.0),
            (dim, dim),
            ([0.0; 4], 0.0),
            Contrast::None,
            0.5,
            1.0,
        )
    };
    crate::scene::pass(
        renderer,
        &glass_inside::SHADER,
        &params,
        Some(behind),
        shown,
    )
    .expect("inside draws");
    let region = Region {
        x: 0,
        y: size / 2,
        width: size,
        height: 1,
    };
    renderer
        .read(shown, region)
        .and_then(|r| r.rgba())
        .expect("reads row")
}

#[test]
fn frosted_interior_stays_unmagnified_while_clear_lens_magnifies() {
    const SIZE: u32 = 200;
    const STEP_X: u32 = 40;
    let mut renderer = renderer();
    let bytes: Vec<u8> = (0..SIZE)
        .flat_map(|_| {
            (0..SIZE).flat_map(|x| {
                let v = if x < STEP_X { 0u8 } else { 255u8 };
                [v, v, v, 255]
            })
        })
        .collect();
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("step uploads");
    let shown = crate::gpu::texture(
        &mut renderer,
        "interior_mag",
        (SIZE.cast_signed(), SIZE.cast_signed()),
    )
    .expect("target");
    let frosted = render_step_inside(&mut renderer, &behind, &shown, SIZE, false, 1.0);
    assert!(
        frosted[(STEP_X as usize - 2) * 4] < 20 && frosted[(STEP_X as usize + 2) * 4] > 235,
        "frosted glass interior must keep backdrop locked 1:1 without magnifying"
    );
    let lens_row = render_step_inside(&mut renderer, &behind, &shown, SIZE, true, 0.5);
    assert!(
        lens_row[(STEP_X as usize - 4) * 4] > 200,
        "clear convex lens must still magnify interior pixels inward"
    );
}

fn fading_pane_edge_luma(
    renderer: &mut Renderer,
    behind: &Texture,
    shown: &Texture,
    size: u32,
    opacity: f32,
) -> f32 {
    let extent = crate::geometry::Size::from((size.cast_signed(), size.cast_signed()));
    let elements = Pane {
        id: Id::new(),
        inside_id: Id::new(),
        blur: behind.clone(),
        history: Rc::new(History::default()),
        area: Rectangle::from_size(extent),
        shape: Placed {
            opacity,
            ..placed(f64::from(size), 0.0, 1.0)
        },
        contrast: Contrast::None,
        clarity: 0.5,
        refraction: 1.0,
        bend: Bend::Inward,
        white: 1.0,
        rimmed: false,
        lens: false,
        clip: None,
        normalize_alpha: false,
        behind: None,
    }
    .elements();
    crate::scene::draw_into(
        renderer,
        shown,
        elements,
        extent,
        Transform::Normal,
        [0.0; 4],
    )
    .expect("draws fading pane");
    let region = Region {
        x: 1,
        y: size / 2,
        width: 1,
        height: 1,
    };
    let px = renderer
        .read(shown, region)
        .and_then(|r| r.rgba())
        .expect("reads edge pixel");
    f32::from(px[1]) / opacity
}

#[test]
fn fading_frosted_bevel_relaxes_refraction_with_alpha() {
    const SIZE: u32 = 128;
    let mut renderer = renderer();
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
        .expect("ramp uploads");
    let shown = crate::gpu::texture(
        &mut renderer,
        "fade_bevel",
        (SIZE.cast_signed(), SIZE.cast_signed()),
    )
    .expect("target");
    let settled = fading_pane_edge_luma(&mut renderer, &behind, &shown, SIZE, 1.0);
    let fading = fading_pane_edge_luma(&mut renderer, &behind, &shown, SIZE, 0.25);
    assert!(
        settled > 165.0 && fading < 90.0,
        "fading frosted bevel must relax inward refraction at low opacity: settled={settled:.1}, fading={fading:.1}"
    );
}

#[test]
fn convex_squircle_bevel_refracts_smoothly_across_mid_bezel_without_outer_cliff() {
    let mut renderer = renderer();
    let inward = across_the_left_edge(&mut renderer, Bend::Inward);
    // For a 128px pane at refraction=1.0, bezel=28 and bend=116. At x=10 (t ~ 0.375),
    // the unbent ramp value is 21, while the convex squircle bevel pulls significantly
    // further inward than the old steep n=5 + u^1.15 cliff and tapers smoothly to match
    // the unbent interior at x >= 28.
    let mid_bezel = inward[10][1];
    let late_bezel = inward[16][1];
    let interior = inward[29][1];
    assert!(
        mid_bezel > 42 && late_bezel > 38,
        "convex squircle bevel should carry smooth refraction across mid-bezel: mid(x=10)={mid_bezel}, late(x=16)={late_bezel}, row={inward:?}"
    );
    assert!(
        inward[28][1].abs_diff(interior) <= 3,
        "convex squircle bevel must meet interior cleanly at depth == bezel: x28={}, x29={interior}",
        inward[28][1]
    );
}

#[test]
fn thin_pill_inward_refraction_clamps_without_center_axis_inversion() {
    const WIDTH: u32 = 160;
    const HEIGHT: u32 = 40;
    let mut renderer = renderer();
    // Top half dark, bottom half bright white: if top bevel rays crossed the
    // center axis y = 20, top edge pixels would sample white from the bottom half.
    let mut bytes = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
    for y in 0..HEIGHT {
        let color = if y < HEIGHT / 2 {
            [20u8, 20, 20, 255]
        } else {
            [240u8, 240, 240, 255]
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
        .expect("split backdrop uploads");
    let shown = crate::gpu::texture(
        &mut renderer,
        "no_invert",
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
    let (bezel, bend) = shape.bevel(1.0, Bend::Inward);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        rimmed: 0.0,
        refraction: 1.0,
        ..pane_params(
            size.into(),
            (0.0, 0.0),
            size,
            (shape.radii, 0.0),
            Contrast::None,
            0.0,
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
    let top_col = renderer
        .read(
            &shown,
            Region {
                x: WIDTH / 2,
                y: 0,
                width: 1,
                height: HEIGHT / 2 - 2,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads top half");
    assert!(
        top_col.chunks(4).all(|px| px[1] < 160),
        "inward refraction must not cross pill center axis to mirror bottom half: {top_col:?}"
    );
}
