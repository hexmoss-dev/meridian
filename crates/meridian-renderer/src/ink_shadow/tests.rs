use std::{cell::RefCell, sync::Arc};

use drm_fourcc::DrmFourcc;
use meridian_vulkan::Region;

use super::*;
use crate::{
    face::Face,
    geometry::{Point, Size},
    gpu::{self, testing::Gpu},
    raster::Rasterizer,
    scene,
    text::{Glyphs, Run},
};

#[test]
fn white_ink_casts_dark_drop_shadow_dark_ink_casts_light_lift_and_mid_crosses_zero() {
    let white = InkShadow::for_ink([1.0, 1.0, 1.0, 1.0], 2.0, &Target::SDR).expect("white shadow");
    assert!(white.color[0].abs() < 1e-6);
    assert!(white.color[1].abs() < 1e-6);
    assert!(white.color[2].abs() < 1e-6);
    assert!((white.color[3] - 0.58).abs() < 1e-4);
    assert!(white.offset[1] > 1.0 && white.radius > 2.0);

    let dark_ch = f32::from(0x12_u8) / 255.0;
    let dark =
        InkShadow::for_ink([dark_ch, dark_ch, dark_ch, 1.0], 2.0, &Target::SDR).expect("dark lift");
    assert!((dark.color[0] - dark.color[3]).abs() < 1e-4);
    assert!((dark.color[3] - 0.54).abs() < 1e-4);
    assert!(dark.offset[0].abs() < 1e-6 && dark.offset[1].abs() < 1e-6);
    assert!(dark.radius > 2.0);

    assert_eq!(
        InkShadow::for_ink([0.5, 0.5, 0.5, 1.0], 2.0, &Target::SDR),
        None,
        "midpoint luma must cross zero cleanly without a gray halo"
    );
    assert_eq!(
        InkShadow::for_ink([1.0, 1.0, 1.0, 0.0], 2.0, &Target::SDR),
        None
    );

    let dim = InkShadow::for_ink([1.0, 1.0, 1.0, 0.5], 1.0, &Target::SDR).expect("dim white");
    assert!((dim.color[3] - 0.29).abs() < 1e-4);
}

#[test]
fn glass_coverage_tracks_adaptive_panes_and_suppresses_inside_opaque_controls() {
    let mut coverage = GlassCoverage::default();
    let label = Rectangle::new((20, 20).into(), (60, 16).into());
    assert!(!coverage.over_glass(label));

    let glass_card = Rectangle::new((0, 0).into(), (240, 120).into());
    coverage.push_adaptive_glass(glass_card);
    assert!(coverage.over_glass(label));

    let outside = Rectangle::new((300, 20).into(), (40, 16).into());
    assert!(!coverage.over_glass(outside));

    let solid_button = Rectangle::new((140, 16).into(), (84, 32).into());
    coverage.push_opaque_cover(solid_button);
    let inside_button = Rectangle::new((152, 24).into(), (60, 16).into());
    assert!(
        !coverage.over_glass(inside_button),
        "text inside a solid opaque button over glass must stay unshadowed"
    );
    assert!(
        coverage.over_glass(label),
        "sibling text outside the opaque button keeps its glass legibility shadow"
    );
}

fn upload_bar_icon(gpu: &mut Gpu) -> Sampled<Texture> {
    const ICON: u32 = 16;
    let mut bytes = vec![0u8; (ICON * ICON * 4) as usize];
    for y in 4..12 {
        for x in 6..10 {
            let at = ((y * ICON + x) * 4) as usize;
            bytes[at..at + 4].copy_from_slice(&[0, 0, 0, 255]);
        }
    }
    let texture = gpu
        .renderer
        .import_memory(
            &bytes,
            DrmFourcc::Abgr8888 as u32,
            (ICON, ICON),
            ICON as usize * 4,
            false,
        )
        .expect("icon uploads");
    Sampled {
        image: texture,
        src: Rectangle::from_size((f64::from(ICON), f64::from(ICON)).into()),
        transform: Transform::Normal,
        content: None,
    }
}

fn draw_and_sample_pixel(
    gpu: &mut Gpu,
    target: &Texture,
    element: OutputElement,
    clear: [f32; 4],
    at: (u32, u32),
) -> Vec<u8> {
    let (w, h) = target.size();
    scene::draw_into(
        &mut gpu.renderer,
        target,
        vec![element],
        Size::from((w.cast_signed(), h.cast_signed())),
        Transform::Normal,
        clear,
    )
    .expect("draws element");
    gpu.renderer
        .read(
            target,
            Region {
                x: at.0,
                y: at.1,
                width: 1,
                height: 1,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads pixel")
}

#[test]
fn palette_and_symbolic_shadow_shaders_cast_halo_on_contrast_backdrop_and_vanish_on_match() {
    const CANVAS: i32 = 48;
    let mut gpu = Gpu::any().expect("a GPU");
    let sampled = upload_bar_icon(&mut gpu);
    let rect = Rectangle::new((16, 16).into(), (16, 16).into());
    let white_shadow = InkShadow::for_ink([1.0, 1.0, 1.0, 1.0], 1.0, &Target::SDR);
    let dark_shadow = InkShadow::for_ink([0.07, 0.07, 0.07, 1.0], 1.0, &Target::SDR);
    let target = gpu::texture(&mut gpu.renderer, "sym_shadow", (CANVAS, CANVAS)).expect("target");

    let white_icon = symbolic_icon(
        Id::new(),
        rect,
        sampled.clone(),
        [1.0, 1.0, 1.0, 1.0],
        white_shadow,
    );
    let below_stroke = draw_and_sample_pixel(&mut gpu, &target, white_icon, [1.0; 4], (24, 28));
    assert!(
        below_stroke[1] < 230,
        "white symbolic icon over white must cast visible dark legibility shadow: {below_stroke:?}"
    );

    let pal_white = palette_icon(
        Id::new(),
        rect,
        sampled.clone(),
        [[0.07, 0.07, 0.07, 1.0]; 4],
        dark_shadow,
    );
    let beside_on_white = draw_and_sample_pixel(&mut gpu, &target, pal_white, [1.0; 4], (21, 24));
    assert_eq!(
        beside_on_white,
        vec![255, 255, 255, 255],
        "light lift on dark icon must remain invisible over pure white"
    );

    let pal_black = palette_icon(
        Id::new(),
        rect,
        sampled,
        [[0.07, 0.07, 0.07, 1.0]; 4],
        dark_shadow,
    );
    let beside_on_black =
        draw_and_sample_pixel(&mut gpu, &target, pal_black, [0.0, 0.0, 0.0, 1.0], (21, 24));
    assert!(
        beside_on_black[1] >= 25,
        "dark palette icon over dark backdrop must lift surrounding pixels for legibility: {beside_on_black:?}"
    );
}

fn load_test_face() -> Arc<Face> {
    const SANS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../meridian-testing/fonts/InterVariable.ttf"
    );
    let font_data = if std::path::Path::new(SANS).is_file() {
        let bytes = std::fs::read(SANS).expect("test font exists");
        meridian_text::FontData::new(meridian_text::Blob::from(bytes), 0)
    } else {
        assert!(
            !std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
                .is_file(),
            "missing workspace test font at {SANS}"
        );
        let mut typesetter = meridian_text::Typesetter::default();
        typesetter
            .set("I", &meridian_text::Font::BODY, None)
            .runs
            .into_iter()
            .next()
            .expect("a fallback system sans run")
            .font
    };
    Arc::new(Face::of(&font_data, &[]).expect("face loads"))
}

fn draw_and_luma_extrema(
    gpu: &mut Gpu,
    target: &Texture,
    elements: Vec<OutputElement>,
    clear: [f32; 4],
) -> (u8, u8) {
    let (w, h) = target.size();
    scene::draw_into(
        &mut gpu.renderer,
        target,
        elements,
        Size::from((w.cast_signed(), h.cast_signed())),
        Transform::Normal,
        clear,
    )
    .expect("draws text");
    let pixels = gpu
        .renderer
        .read(
            target,
            Region {
                x: 0,
                y: 0,
                width: w,
                height: h,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads text target");
    let (mut lo, mut hi) = (255u8, 0u8);
    for px in pixels.as_chunks::<4>().0 {
        lo = lo.min(px[1]);
        hi = hi.max(px[1]);
    }
    (lo, hi)
}

#[test]
fn glyphs_shadow_shader_casts_dark_shadow_and_light_lift_without_affecting_plain_text() {
    use skrifa::MetadataProvider;

    const W: i32 = 64;
    const H: i32 = 48;

    let mut gpu = Gpu::any().expect("a GPU");
    let face = load_test_face();
    let glyph = face.font().charmap().map('I').expect("glyph 'I'").to_u32();
    let glyphs = Glyphs::default();
    let raster = RefCell::new(Rasterizer::default());
    let bounds = Rectangle::from_size(Size::from((W, H)));
    let run = Run {
        foreground: [1.0, 1.0, 1.0, 1.0],
        face: &face,
        ppem: 24.0,
        stretch: 1.0,
        skew: 0.0,
        embolden: false,
    };
    let (placed, _) = glyphs
        .place(
            &mut gpu.renderer,
            run,
            [(glyph, Point::from((28.0, 32.0)))],
            bounds,
        )
        .expect("places glyph");
    glyphs
        .flush(&mut gpu.renderer, &mut raster.borrow_mut())
        .expect("flushes glyph");
    assert_eq!(placed.len(), 1);

    let mut pieces = Vec::new();
    let mut plain_els = Vec::new();
    drawn_text(&placed, [1.0; 4], None, &mut pieces, &mut plain_els);
    assert_eq!(plain_els.len(), 1);
    assert_eq!(plain_els[0].kind(), "glyphs");

    let mut shadowed_els = Vec::new();
    let white_shadow = InkShadow::for_ink([1.0; 4], 1.0, &Target::SDR);
    drawn_text(
        &placed,
        [1.0; 4],
        white_shadow,
        &mut pieces,
        &mut shadowed_els,
    );
    assert_eq!(shadowed_els.len(), 1);
    assert_eq!(shadowed_els[0].kind(), "glyphs_shadow");

    let target = gpu::texture(&mut gpu.renderer, "glyph_shadow", (W, H)).expect("target");
    let (darkest, _) = draw_and_luma_extrema(&mut gpu, &target, shadowed_els, [1.0; 4]);
    assert!(
        darkest < 230,
        "white text over white must cast visible dark legibility shadow: min luma {darkest}"
    );

    let mut dark_els = Vec::new();
    let dark_shadow = InkShadow::for_ink([0.07, 0.07, 0.07, 1.0], 1.0, &Target::SDR);
    drawn_text(
        &placed,
        [0.07, 0.07, 0.07, 1.0],
        dark_shadow,
        &mut pieces,
        &mut dark_els,
    );
    let (_, brightest) = draw_and_luma_extrema(&mut gpu, &target, dark_els, [0.0, 0.0, 0.0, 1.0]);
    assert!(
        brightest >= 25,
        "dark text over pure black must cast visible crisp light lift: max luma {brightest}"
    );
}
