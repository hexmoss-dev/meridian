use super::*;
use crate::{
    gpu::{self, testing::Gpu},
    raster::Outline,
    scene,
};

#[test]
fn pages_past_the_most_kept_go_once_frames_no_longer_draw_from_them() {
    let mut gpu = Gpu::any().expect("a GPU");
    let glyphs = Glyphs::default();
    glyphs.prepare(Hinting::Slight);
    let whole = Size::from((PAGE, PAGE));
    let mut atlas = glyphs.0.borrow_mut();
    let first = (0..=MAX_PAGES)
        .map(|_| {
            atlas
                .allocate(&mut gpu.renderer, whole, false)
                .expect("room")
        })
        .collect::<Vec<_>>()[0]
        .expect("a page");
    let generation = atlas.generation;
    atlas.entries.insert(
        Key {
            face: 1,
            glyph: 1,
            ppem: 64,
            stretch: 256,
            step: 0,
            skew: 0,
            embolden: false,
            tint: [0; 4],
        },
        Entry {
            bounds: Some(Rectangle::from_size(whole)),
            slot: Some(first),
            used: generation,
            color: None,
        },
    );
    assert_eq!(
        atlas.pages.len(),
        MAX_PAGES + 1,
        "every page drawn from kept"
    );
    drop(atlas);

    // The next frame may still show what the last drew.
    glyphs.prepare(Hinting::Slight);
    assert_eq!(glyphs.0.borrow().pages.len(), MAX_PAGES + 1);
    glyphs.prepare(Hinting::Slight);
    let mut atlas = glyphs.0.borrow_mut();
    assert_eq!(atlas.pages.len(), MAX_PAGES);
    assert!(atlas.pages.iter().all(|page| page.id != first.0));
    assert!(atlas.entries.values().all(|entry| entry.slot.is_none()));

    // Full, and none drawn from this frame: the oldest is made again.
    let ids: Vec<u64> = atlas.pages.iter().map(|page| page.id).collect();
    let (made, _) = atlas
        .allocate(&mut gpu.renderer, whole, false)
        .expect("room")
        .expect("a page");
    assert_eq!(atlas.pages.len(), MAX_PAGES);
    assert!(!ids.contains(&made));
    assert!(!atlas.pages.iter().any(|page| page.id == ids[0]));
}

#[test]
fn another_hinting_starts_over() {
    let mut gpu = Gpu::any().expect("a GPU");
    let glyphs = Glyphs::default();
    glyphs.prepare(Hinting::Slight);
    glyphs
        .0
        .borrow_mut()
        .allocate(&mut gpu.renderer, (8, 8).into(), false)
        .expect("room");
    glyphs.prepare(Hinting::Slight);
    assert_eq!(glyphs.0.borrow().pages.len(), 1);
    glyphs.prepare(Hinting::None);
    assert!(glyphs.0.borrow().pages.is_empty());
}

#[test]
fn a_glyph_kept_as_a_picture_is_drawn_into_a_page_of_colour() {
    use super::strikes::tests::{FONTS, face, square};

    let mut gpu = Gpu::any().expect("a GPU");
    let glyphs = Glyphs::default();
    glyphs.prepare(Hinting::Slight);
    let face = Arc::new(face(FONTS[0]));
    let run = Run {
        face: &face,
        ppem: 32.0,
        stretch: 1.0,
        skew: 0.0,
        embolden: false,
        foreground: [0.0, 0.0, 0.0, 1.0],
    };
    let (placed, large) = glyphs
        .place(
            &mut gpu.renderer,
            run,
            [(square(&face), Point::from((10.0, 40.0)))],
            Rectangle::from_size((100, 100).into()),
        )
        .expect("placed");
    glyphs
        .flush(&mut gpu.renderer, &mut Rasterizer::default())
        .expect("drawn");
    assert!(large.is_empty());
    let [glyph] = placed.as_slice() else {
        panic!("one glyph placed: {placed:?}");
    };
    assert!(glyph.color);
    assert_eq!(glyph.place, Rectangle::new((9, 13).into(), (34, 34).into()));
    let image = crate::gpu::testing::read(
        &mut gpu.renderer,
        &glyph.page,
        Rectangle::new(glyph.source, glyph.place.size),
    )
    .expect("read back");
    let pixel = |x: i32, y: i32| {
        let at = ((y * glyph.place.size.w + x) * 4) as usize;
        &image.pixels[at..at + 4]
    };
    assert_eq!(pixel(4, 16), [255, 0, 0, 255]);
    assert_eq!(pixel(30, 16), [0, 0, 255, 255]);
}

#[test]
fn a_glyph_is_drawn_from_where_it_is_in_its_page() {
    let mut gpu = Gpu::any().expect("a GPU");
    let page =
        gpu::texture_of(&mut gpu.renderer, "test", DrmFourcc::R8, (PAGE, PAGE)).expect("a page");
    // Nothing at the page's top left, all covered at (40, 40).
    let mut square = Outline::default();
    square.move_to(0.0, 0.0);
    square.line_to(10.0, 0.0);
    square.line_to(10.0, 10.0);
    square.line_to(0.0, 10.0);
    let lines = square.lines();
    let shape = |lines| Shape {
        lines,
        size: Size::from((10, 10)),
        rule: Rule::NonZero,
    };
    Rasterizer::default()
        .rasterize(
            &mut gpu.renderer,
            &page,
            &[
                (shape(&[]), Point::from((0, 0))),
                (shape(&lines), Point::from((40, 40))),
            ],
        )
        .expect("rasterized");
    let glyph = Placed {
        page,
        source: Point::from((40, 40)),
        place: Rectangle::new((20, 30).into(), (10, 10).into()),
        color: false,
    };
    let mut elements = Vec::new();
    drawn(
        &[glyph],
        [0.0, 0.0, 1.0, 1.0],
        &mut Vec::new(),
        &mut elements,
    );
    let texture = gpu::texture(&mut gpu.renderer, "test", (64, 64)).expect("a texture");
    scene::draw_into(
        &mut gpu.renderer,
        &texture,
        elements,
        Size::from((64, 64)),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("drawn");
    let image = crate::gpu::testing::read(
        &mut gpu.renderer,
        &texture,
        Rectangle::new((20, 30).into(), (10, 10).into()),
    )
    .expect("read back");
    assert!(
        image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|&pixel| pixel == [0, 0, 255, 255]),
        "{:?}",
        &image.pixels[..8]
    );
}

#[test]
fn color_glyph_keeps_full_alpha_when_text_color_is_dimmed() {
    let mut gpu = Gpu::any().expect("a GPU");
    let page = gpu::texture(&mut gpu.renderer, "test", (16, 16)).expect("a page");
    let glyph = Placed {
        page,
        source: Point::from((0, 0)),
        place: Rectangle::new((0, 0).into(), (16, 16).into()),
        color: true,
    };
    let mut elements = Vec::new();
    drawn(
        std::slice::from_ref(&glyph),
        [0.0, 0.0, 0.0, 0.62],
        &mut Vec::new(),
        &mut elements,
    );
    assert_eq!(elements.len(), 1);
    assert!((elements[0].alpha - 1.0).abs() < f32::EPSILON);

    let mut hidden = Vec::new();
    drawn(&[glyph], [0.0, 0.0, 0.0, 0.0], &mut Vec::new(), &mut hidden);
    assert!(hidden.is_empty());
}

fn test_face() -> Arc<Face> {
    const SANS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../meridian-testing/fonts/InterVariable.ttf"
    );
    let font_data = if std::path::Path::new(SANS).is_file() {
        let bytes = std::fs::read(SANS).expect("the tests' font");
        meridian_text::FontData::new(meridian_text::Blob::from(bytes), 0)
    } else {
        assert!(
            !std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
                .is_file(),
            "missing workspace test font at {SANS}"
        );
        let mut typesetter = meridian_text::Typesetter::default();
        typesetter
            .set("H", &meridian_text::Font::BODY, None)
            .runs
            .into_iter()
            .next()
            .expect("a fallback system sans run")
            .font
    };
    Arc::new(Face::of(&font_data, &[]).expect("a face"))
}

#[test]
fn full_hinting_snaps_horizontal_pen_to_whole_pixels() {
    let mut gpu = Gpu::any().expect("a GPU");
    let face = test_face();
    let glyph_id = face.font().charmap().map('H').expect("glyph H").to_u32();
    let run = Run {
        face: &face,
        ppem: 16.0,
        stretch: 1.0,
        skew: 0.0,
        embolden: false,
        foreground: [1.0; 4],
    };
    let bounds = Rectangle::from_size((200, 100).into());

    let full = Glyphs::default();
    full.prepare(Hinting::Full);
    let (placed_full, _) = full
        .place(
            &mut gpu.renderer,
            run,
            [
                (glyph_id, Point::from((10.0, 30.0))),
                (glyph_id, Point::from((10.25, 30.0))),
                (glyph_id, Point::from((10.75, 30.0))),
            ],
            bounds,
        )
        .expect("placed under full hinting");
    assert_eq!(placed_full.len(), 3);
    let entries_full = full.0.borrow();
    assert_eq!(
        entries_full.entries.len(),
        1,
        "full hinting must collapse fractional x offsets to step 0"
    );
    assert!(
        entries_full.entries.keys().all(|key| key.step == 0),
        "full hinting must use step 0 only"
    );
    assert_eq!(placed_full[0].place.loc.x, placed_full[1].place.loc.x);
    assert_eq!(placed_full[2].place.loc.x, placed_full[0].place.loc.x + 1);

    let slight = Glyphs::default();
    slight.prepare(Hinting::Slight);
    slight
        .place(
            &mut gpu.renderer,
            run,
            [
                (glyph_id, Point::from((10.0, 30.0))),
                (glyph_id, Point::from((10.25, 30.0))),
                (glyph_id, Point::from((10.75, 30.0))),
            ],
            bounds,
        )
        .expect("placed under slight hinting");
    assert_eq!(
        slight.0.borrow().entries.len(),
        3,
        "slight hinting must preserve distinct subpixel steps"
    );
}

fn rasterized_glyph(
    gpu: &mut Gpu,
    face: &Arc<Face>,
    glyph_id: u32,
    ppem: f64,
    skew: f32,
    embolden: bool,
) -> (Placed, Vec<u8>) {
    let glyphs = Glyphs::default();
    glyphs.prepare(Hinting::Slight);
    let run = Run {
        face,
        ppem,
        stretch: 1.0,
        skew,
        embolden,
        foreground: [1.0; 4],
    };
    let (placed, _) = glyphs
        .place(
            &mut gpu.renderer,
            run,
            [(glyph_id, Point::from((40.0, 80.0)))],
            Rectangle::from_size((200, 200).into()),
        )
        .expect("placed glyph");
    glyphs
        .flush(&mut gpu.renderer, &mut Rasterizer::default())
        .expect("rasterized glyph");
    let placed = placed.into_iter().next().expect("one placed glyph");
    let image = crate::gpu::testing::read(
        &mut gpu.renderer,
        &placed.page,
        Rectangle::new(placed.source, placed.place.size),
    )
    .expect("read back");
    let pixels = image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| px[0])
        .collect();
    (placed, pixels)
}

fn row_centroid(pixels: &[u8], width: usize, row: usize) -> Option<f64> {
    let start = row * width;
    let (sum_wx, sum_w) = pixels[start..start + width].iter().enumerate().fold(
        (0.0_f64, 0.0_f64),
        |(wx, w), (x, &cov)| {
            let cov = f64::from(cov);
            (wx + cov * x as f64, w + cov)
        },
    );
    (sum_w > 0.0).then_some(sum_wx / sum_w)
}

#[test]
fn synthetic_oblique_slants_manrope_and_embolden_thickens_glyph() {
    let mut gpu = Gpu::any().expect("a GPU");
    let manrope_path = std::path::Path::new("/usr/share/meridian/fonts/Manrope[wght].ttf");
    let face = if manrope_path.is_file() {
        let bytes = std::fs::read(manrope_path).expect("Manrope font");
        let font_data = meridian_text::FontData::new(meridian_text::Blob::from(bytes), 0);
        Arc::new(Face::of(&font_data, &[]).expect("Manrope face"))
    } else {
        test_face()
    };
    let stem_glyph = face.font().charmap().map('I').expect("glyph I").to_u32();

    let (upright_placed, upright_px) =
        rasterized_glyph(&mut gpu, &face, stem_glyph, 48.0, 0.0, false);
    let (slanted_placed, slanted_px) =
        rasterized_glyph(&mut gpu, &face, stem_glyph, 48.0, 14.0, false);

    let upright_w = upright_placed.place.size.w as usize;
    let upright_h = upright_placed.place.size.h as usize;
    let slanted_w = slanted_placed.place.size.w as usize;
    let slanted_h = slanted_placed.place.size.h as usize;

    let upright_top = row_centroid(&upright_px, upright_w, 3).expect("upright top");
    let upright_bot = row_centroid(&upright_px, upright_w, upright_h - 4).expect("upright bot");
    let slanted_top = row_centroid(&slanted_px, slanted_w, 3).expect("slanted top");
    let slanted_bot = row_centroid(&slanted_px, slanted_w, slanted_h - 4).expect("slanted bot");

    assert!(
        (upright_top - upright_bot).abs() < 1.0,
        "upright stem should be vertical: top={upright_top} bot={upright_bot}"
    );
    assert!(
        slanted_top - slanted_bot > 4.0,
        "14-degree synthetic oblique must lean top right of bottom: top={slanted_top} bot={slanted_bot}"
    );

    let bold_glyph = face.font().charmap().map('H').expect("glyph H").to_u32();
    let (reg_placed, reg_px) = rasterized_glyph(&mut gpu, &face, bold_glyph, 48.0, 0.0, false);
    let (bold_placed, bold_px) = rasterized_glyph(&mut gpu, &face, bold_glyph, 48.0, 0.0, true);

    let reg_cov: u64 = reg_px.iter().map(|&v| u64::from(v)).sum();
    let bold_cov: u64 = bold_px.iter().map(|&v| u64::from(v)).sum();
    assert!(
        bold_placed.place.size.w > reg_placed.place.size.w,
        "emboldened glyph must be wider: bold={} vs reg={}",
        bold_placed.place.size.w,
        reg_placed.place.size.w
    );
    assert!(
        bold_cov > reg_cov + reg_cov / 10,
        "emboldened glyph must carry substantially more coverage: bold={bold_cov} vs reg={reg_cov}"
    );
}

#[test]
fn color_atlas_caps_single_frame_memory_growth() {
    let mut gpu = Gpu::any().expect("a GPU");
    let glyphs = Glyphs::default();
    glyphs.prepare(Hinting::Slight);
    let whole = Size::from((PAGE, PAGE));
    let mut allocated = 0;
    {
        let mut atlas = glyphs.0.borrow_mut();
        for _ in 0..20 {
            if atlas
                .allocate(&mut gpu.renderer, whole, true)
                .expect("allocate")
                .is_some()
            {
                allocated += 1;
            }
        }
    }
    assert!(
        allocated <= 16,
        "single-frame color atlas allocations must stop at the byte cap, got {allocated}"
    );
    assert!(allocated > 0);

    // Once earlier pages go stale, allocation evicts them and succeeds again.
    glyphs.prepare(Hinting::Slight);
    glyphs.prepare(Hinting::Slight);
    let slot = glyphs
        .0
        .borrow_mut()
        .allocate(&mut gpu.renderer, whole, true)
        .expect("allocate after eviction");
    assert!(slot.is_some());
}

#[test]
fn foreground_tinted_glyph_reuses_slot_after_sentinel_eviction() {
    let mut gpu = Gpu::any().expect("a GPU");
    let glyphs = Glyphs::default();
    let face = test_face();
    let glyph_id = face.font().charmap().map('H').expect("glyph H").to_u32();
    let foreground = [0.25_f32, 0.5, 0.75, 1.0];
    let run = Run {
        face: &face,
        ppem: 32.0,
        stretch: 1.0,
        skew: 0.0,
        embolden: false,
        foreground,
    };

    glyphs.prepare(Hinting::Slight);
    let bounds = Rectangle::new((0, -24).into(), (24, 24).into());
    let base_key = Key {
        face: face.id,
        glyph: glyph_id,
        ppem: (run.ppem * 64.0).round() as u32,
        stretch: (run.stretch * 256.0).round() as u32,
        step: 0,
        skew: 0,
        embolden: false,
        tint: [0; 4],
    };
    let tinted_key = Key {
        tint: foreground.map(f32::to_bits),
        ..base_key
    };
    let (original_slot, original_page) = {
        let mut atlas = glyphs.0.borrow_mut();
        let slot = atlas
            .allocate(&mut gpu.renderer, bounds.size, true)
            .expect("color page")
            .expect("color slot");
        let page = atlas
            .pages
            .iter()
            .find(|page| page.id == slot.0)
            .expect("page exists")
            .texture
            .clone();
        let generation = atlas.generation;
        atlas.entries.insert(
            base_key,
            Entry {
                bounds: Some(bounds),
                slot: None,
                used: generation,
                color: Some(Tinted::Yes),
            },
        );
        atlas.entries.insert(
            tinted_key,
            Entry {
                bounds: Some(bounds),
                slot: Some(slot),
                used: generation,
                color: Some(Tinted::Yes),
            },
        );
        (slot, page)
    };

    // Three idle frames evict the untinted sentinel while tinted_key stays resident.
    glyphs.prepare(Hinting::Slight);
    glyphs.prepare(Hinting::Slight);
    glyphs.prepare(Hinting::Slight);
    assert!(
        !glyphs.0.borrow().entries.contains_key(&base_key),
        "untinted sentinel should have been evicted"
    );
    assert!(glyphs.0.borrow().entries.contains_key(&tinted_key));

    let (placed, large) = glyphs
        .place(
            &mut gpu.renderer,
            run,
            [(glyph_id, Point::from((10.0, 40.0)))],
            Rectangle::from_size((200, 200).into()),
        )
        .expect("placed");
    assert!(large.is_empty());
    assert_eq!(placed.len(), 1);
    assert!(placed[0].color);
    assert!(placed[0].page.same(&original_page));
    assert_eq!(
        placed[0].source, original_slot.1,
        "must reuse the resident tinted slot instead of leaking a new shelf allocation"
    );
    let atlas = glyphs.0.borrow();
    assert_eq!(atlas.painted.len(), 0);
    assert_eq!(atlas.pending.len(), 0);
    assert_eq!(atlas.struck.len(), 0);
    assert_eq!(atlas.entries[&tinted_key].slot, Some(original_slot));
}
