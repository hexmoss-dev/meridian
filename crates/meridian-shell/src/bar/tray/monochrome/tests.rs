use super::{Classified, argb_to_rgba, classify};

fn canvas(width: u32, height: u32, fill: [u8; 4]) -> Vec<u8> {
    fill.repeat((width * height) as usize)
}

fn set_pixel(buf: &mut [u8], width: u32, x: u32, y: u32, rgba: [u8; 4]) {
    let at = ((y * width + x) * 4) as usize;
    buf[at..at + 4].copy_from_slice(&rgba);
}

fn pixel_at(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    let raw = [buf[at], buf[at + 1], buf[at + 2], buf[at + 3]];
    if cfg!(target_endian = "little") {
        // SHM premultiplied BGRA -> [R, G, B, A] for assertions.
        [raw[2], raw[1], raw[0], raw[3]]
    } else {
        // SHM premultiplied ARGB -> [R, G, B, A] for assertions.
        [raw[1], raw[2], raw[3], raw[0]]
    }
}

fn fill_rect(buf: &mut [u8], width: u32, (x0, y0, x1, y1): (u32, u32, u32, u32), rgba: [u8; 4]) {
    for y in y0..y1 {
        for x in x0..x1 {
            set_pixel(buf, width, x, y, rgba);
        }
    }
}

#[test]
fn opaque_white_and_dark_monochrome_silhouettes_classify_as_pure_mask() {
    for color in [
        [255, 255, 255, 255],
        [222, 222, 222, 255],
        [35, 38, 41, 255],
        [0, 0, 0, 255],
    ] {
        let mut rgba = canvas(16, 16, [0, 0, 0, 0]);
        fill_rect(&mut rgba, 16, (3, 3, 13, 13), color);
        set_pixel(&mut rgba, 16, 2, 8, [color[0], color[1], color[2], 128]);

        let Classified::Monochrome { mask, overlay } = classify(16, 16, &rgba, false) else {
            panic!("expected monochrome mask for {color:?}");
        };
        assert!(overlay.is_none());
        assert_eq!(pixel_at(&mask, 16, 8, 8), [0, 0, 0, 255]);
        assert_eq!(pixel_at(&mask, 16, 2, 8), [0, 0, 0, 128]);
        assert_eq!(pixel_at(&mask, 16, 0, 0), [0, 0, 0, 0]);
    }
}

#[test]
fn light_disc_with_cutout_and_baked_dark_drop_shadow_strips_shadow() {
    let mut rgba = canvas(24, 24, [0, 0, 0, 0]);
    // Opaque light-gray disc with a transparent inner cutout and a faint dark
    // drop shadow around the rim and inside the cutout.
    for y in 0..24i32 {
        for x in 0..24i32 {
            let dx = x - 12;
            let dy = y - 12;
            let r2 = dx * dx + dy * dy;
            let in_cutout = (x - 12).abs() <= 2 && (y - 12).abs() <= 2;
            if r2 <= 81 && !in_cutout {
                set_pixel(&mut rgba, 24, x as u32, y as u32, [222, 222, 222, 255]);
            } else if r2 <= 105 {
                set_pixel(&mut rgba, 24, x as u32, y as u32, [15, 15, 15, 48]);
            }
        }
    }

    let Classified::Monochrome { mask, overlay } = classify(24, 24, &rgba, false) else {
        panic!("expected light disc with drop shadow to classify as monochrome");
    };
    assert!(overlay.is_none());
    assert_eq!(
        pixel_at(&mask, 24, 12, 6),
        [0, 0, 0, 255],
        "disc body stays full coverage"
    );
    assert!(
        pixel_at(&mask, 24, 12, 12)[3] <= 8,
        "baked dark shadow inside cutout must be stripped, got {:?}",
        pixel_at(&mask, 24, 12, 12)
    );
    assert!(
        pixel_at(&mask, 24, 12, 22)[3] <= 8,
        "baked dark outer rim shadow must be stripped, got {:?}",
        pixel_at(&mask, 24, 12, 22)
    );
}

#[test]
fn multi_tone_high_contrast_grayscale_icons_are_never_flattened() {
    // Opaque light circle with an opaque dark symbol painted inside.
    let mut two_tone = canvas(24, 24, [0, 0, 0, 0]);
    fill_rect(&mut two_tone, 24, (2, 2, 22, 22), [245, 245, 245, 255]);
    fill_rect(&mut two_tone, 24, (7, 7, 17, 17), [20, 20, 20, 255]);
    assert_eq!(classify(24, 24, &two_tone, false), Classified::Color);

    // Shaded multi-stop grayscale icon with luma spread past MAX_LUMA_SPREAD.
    let mut shaded = canvas(24, 24, [0, 0, 0, 0]);
    for y in 2..22 {
        let tone = (160 + (y - 2) * 4) as u8;
        for x in 2..22 {
            set_pixel(&mut shaded, 24, x, y, [tone, tone, tone, 255]);
        }
    }
    assert_eq!(classify(24, 24, &shaded, false), Classified::Color);
}

#[test]
fn colorful_and_dark_chromatic_icons_remain_untouched() {
    // Saturated full-color brand icon.
    let mut vivid = canvas(16, 16, [0, 0, 0, 0]);
    fill_rect(&mut vivid, 16, (2, 2, 14, 14), [53, 132, 228, 255]);
    assert_eq!(classify(16, 16, &vivid, false), Classified::Color);

    // Dark navy icon (chroma = 29, above ACHROMATIC_CHROMA = 20).
    let mut dark_navy = canvas(16, 16, [0, 0, 0, 0]);
    fill_rect(&mut dark_navy, 16, (2, 2, 14, 14), [27, 40, 56, 255]);
    assert_eq!(classify(16, 16, &dark_navy, false), Classified::Color);
}

#[test]
fn monochrome_base_with_colored_badge_splits_and_preserves_enclosed_badge_glyph() {
    let mut rgba = canvas(24, 24, [0, 0, 0, 0]);
    // Monochrome light-gray silhouette covering most of the icon.
    fill_rect(&mut rgba, 24, (2, 2, 20, 20), [222, 222, 222, 255]);
    // Saturated red circular/square status badge in the bottom-right corner
    // with a white unread glyph pixel strictly enclosed inside the badge.
    fill_rect(&mut rgba, 24, (14, 14, 22, 22), [224, 27, 36, 255]);
    fill_rect(&mut rgba, 24, (17, 17, 19, 19), [255, 255, 255, 255]);

    let Classified::Monochrome { mask, overlay } = classify(24, 24, &rgba, false) else {
        panic!("expected monochrome base with colored badge to classify as Monochrome");
    };
    let overlay = overlay.expect("colored badge overlay must be present");

    // Monochrome base goes strictly to the tinted mask, not the color overlay.
    assert_eq!(pixel_at(&mask, 24, 6, 6), [0, 0, 0, 255]);
    assert_eq!(pixel_at(&overlay, 24, 6, 6), [0, 0, 0, 0]);

    // Red badge wall goes strictly to the color overlay, zeroed in mask.
    assert_eq!(pixel_at(&mask, 24, 15, 15), [0, 0, 0, 0]);
    assert_eq!(pixel_at(&overlay, 24, 15, 15), [224, 27, 36, 255]);

    // White glyph enclosed inside the red badge stays in the color overlay so
    // it never turns dark ink on a light panel.
    assert_eq!(pixel_at(&mask, 24, 17, 17), [0, 0, 0, 0]);
    assert_eq!(pixel_at(&overlay, 24, 17, 17), [255, 255, 255, 255]);
}

#[test]
fn dark_monochrome_with_large_white_badge_digit_and_bordered_white_logo_separate_cleanly() {
    // Dark monochrome base with a red corner badge enclosing a white digit
    // large enough to exceed 5% of visible pixels.
    let mut dark_badged = canvas(24, 24, [0, 0, 0, 0]);
    fill_rect(&mut dark_badged, 24, (1, 1, 21, 21), [36, 36, 36, 255]);
    fill_rect(&mut dark_badged, 24, (14, 14, 23, 23), [224, 27, 36, 255]);
    fill_rect(&mut dark_badged, 24, (16, 16, 21, 21), [255, 255, 255, 255]);

    let Classified::Monochrome { mask, overlay } = classify(24, 24, &dark_badged, false) else {
        panic!("dark monochrome icon with white-digit badge must stay Monochrome");
    };
    let overlay = overlay.expect("badge overlay must be present");
    assert_eq!(pixel_at(&mask, 24, 5, 5), [0, 0, 0, 255]);
    assert_eq!(pixel_at(&mask, 24, 18, 18), [0, 0, 0, 0]);
    assert_eq!(pixel_at(&overlay, 24, 18, 18), [255, 255, 255, 255]);

    // White interior framed by a saturated colored border has no unenclosed
    // monochrome base and must remain full-color.
    let mut framed = canvas(24, 24, [0, 0, 0, 0]);
    fill_rect(&mut framed, 24, (2, 2, 22, 22), [53, 132, 228, 255]);
    fill_rect(&mut framed, 24, (4, 4, 20, 20), [255, 255, 255, 255]);
    assert_eq!(classify(24, 24, &framed, false), Classified::Color);
}

#[test]
fn forced_symbolic_preserves_semantic_color_accents_while_tinting_gray_base() {
    let mut rgba = canvas(16, 16, [0, 0, 0, 0]);
    fill_rect(&mut rgba, 16, (2, 2, 10, 14), [46, 52, 54, 255]);
    // Semantic warning/error accent occupying > 25% of pixels.
    fill_rect(&mut rgba, 16, (10, 2, 15, 14), [224, 27, 36, 255]);

    let Classified::Monochrome { mask, overlay } = classify(16, 16, &rgba, true) else {
        panic!("forced symbolic must always produce a Monochrome classification");
    };
    let overlay = overlay.expect("semantic color pixels must stay in overlay");
    assert_eq!(pixel_at(&mask, 16, 4, 8), [0, 0, 0, 255]);
    assert_eq!(pixel_at(&overlay, 16, 12, 8), [224, 27, 36, 255]);
}

#[test]
fn argb_to_rgba_converts_network_byte_order() {
    let argb = [200, 10, 20, 30, 0, 255, 255, 255];
    assert_eq!(
        argb_to_rgba(2, 1, &argb).expect("converted"),
        vec![10, 20, 30, 200, 255, 255, 255, 0]
    );
    assert!(argb_to_rgba(2, 2, &argb).is_none());
}
