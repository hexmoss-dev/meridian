use super::{
    Brush, COLORS, CropRect, Document, Mark, RasterError, Size, brush_icon, contrast_ink,
    crop_icon, crop_pixels, rasterize_marks,
};
use crate::image::Pixels;

fn solid_pixels(width: u32, height: u32, rgba: [u8; 4]) -> Pixels {
    let mut raw = Vec::with_capacity(width as usize * height as usize * 4);
    for _ in 0..(width * height) {
        raw.extend_from_slice(&rgba);
    }
    Pixels::from_straight_rgba(width, height, &raw).expect("solid test pixels")
}

fn rgba_at(pixels: &Pixels, x: u32, y: u32) -> [u8; 4] {
    let straight = pixels.straight();
    let idx = (y as usize * pixels.width as usize + x as usize) * 4;
    [
        straight[idx],
        straight[idx + 1],
        straight[idx + 2],
        straight[idx + 3],
    ]
}

#[test]
fn document_tracks_marks_crop_undo_redo_and_dirty_state() {
    let mut doc = Document::new();
    let red = COLORS[0].color;
    assert!(!doc.is_dirty());
    assert!(!doc.can_undo());
    assert!(!doc.can_redo());

    assert!(doc.begin_mark(Brush::Pen, (10.0, 10.0), red, Size::Medium));
    assert!(doc.extend_mark((40.0, 10.0)));
    assert_eq!(doc.visible_marks().count(), 1);
    assert!(doc.finish_mark());
    assert!(doc.is_dirty());
    assert!(doc.can_undo());
    assert_eq!(doc.marks().len(), 1);

    assert_eq!(doc.add_step((20.0, 20.0), red, Size::Small), 1);
    assert_eq!(doc.add_step((40.0, 40.0), red, Size::Small), 2);
    assert!(!doc.add_text((5.0, 5.0), "   ", red, Size::Medium));
    assert!(doc.add_text((5.0, 5.0), "Label", red, Size::Medium));
    assert_eq!(doc.marks().len(), 4);

    assert!(doc.set_crop(Some(CropRect::new(5.0, 5.0, 50.0, 40.0)), (100, 80)));
    assert_eq!(doc.crop(), Some(CropRect::new(5.0, 5.0, 50.0, 40.0)));

    assert!(doc.undo());
    assert_eq!(doc.crop(), None);
    assert!(doc.can_redo());

    assert!(doc.redo());
    assert_eq!(doc.crop(), Some(CropRect::new(5.0, 5.0, 50.0, 40.0)));

    while doc.undo() {}
    assert!(!doc.is_dirty());
    assert_eq!(doc.marks(), &[]);
    assert_eq!(doc.crop(), None);
}

#[test]
fn crop_rect_normalizes_clamps_moves_and_resizes_within_bounds() {
    let rect = CropRect::between((60.0, 50.0), (20.0, 10.0));
    assert_eq!(rect, CropRect::new(20.0, 10.0, 40.0, 40.0));
    assert!(rect.contains((30.0, 30.0)));
    assert!(!rect.contains((10.0, 10.0)));
    assert_eq!(rect.handle_at((20.0, 10.0), 6.0), Some((-1, -1)));
    assert_eq!(rect.handle_at((60.0, 50.0), 6.0), Some((1, 1)));

    let moved = rect.moved((100.0, -50.0), (100.0, 80.0));
    assert_eq!(moved, CropRect::new(60.0, 0.0, 40.0, 40.0));

    let resized = rect.resized((1, 1), (-100.0, 20.0), (100.0, 80.0), 12.0);
    assert!(resized.width >= 12.0);
    assert!(resized.x >= 0.0 && resized.x + resized.width <= 100.0);

    let mut doc = Document::new();
    assert!(!doc.set_crop(Some(CropRect::full(100, 80)), (100, 80)));
    assert!(!doc.is_dirty());
}

#[test]
fn rasterize_pen_highlighter_arrow_and_box_paint_expected_pixels() {
    let white = solid_pixels(120, 80, [255, 255, 255, 255]);
    let red = COLORS[0].color;
    let blue = COLORS[3].color;

    let mut pen = Mark::begin(Brush::Pen, (10.0, 20.0), red, Size::Medium).expect("pen");
    pen.extend((60.0, 20.0));

    let mut hi = Mark::begin(Brush::Highlighter, (10.0, 45.0), blue, Size::Small).expect("hi");
    hi.extend((35.0, 45.0));
    hi.extend((60.0, 45.0));

    let mut arrow = Mark::begin(Brush::Arrow, (70.0, 60.0), red, Size::Small).expect("arrow");
    arrow.extend((105.0, 20.0));

    let mut boxed = Mark::begin(Brush::Box, (80.0, 50.0), blue, Size::Small).expect("box");
    boxed.extend((110.0, 70.0));

    let out = rasterize_marks(&white, &[pen, hi, arrow, boxed], None).expect("rasterized");
    assert_eq!(rgba_at(&out, 30, 20), [0xe6, 0x2d, 0x42, 255]);

    // Highlighter joint at x=35 must have identical blended alpha as segment interior at x=25.
    let joint = rgba_at(&out, 35, 45);
    let mid = rgba_at(&out, 25, 45);
    assert_eq!(
        joint, mid,
        "highlighter joint must not double-blend over segment interior"
    );
    assert_ne!(mid, [255, 255, 255, 255]);

    assert_ne!(rgba_at(&out, 88, 40), [255, 255, 255, 255], "arrow shaft");
    assert_ne!(rgba_at(&out, 95, 50), [255, 255, 255, 255], "box top edge");
    assert_eq!(
        rgba_at(&out, 95, 60),
        [255, 255, 255, 255],
        "box interior stays untouched"
    );
}

#[test]
fn rasterize_redact_averages_blocks_and_step_and_text_render_glyphs() {
    let mut raw = Vec::with_capacity(100 * 60 * 4);
    for _y in 0..60 {
        for x in 0..100 {
            if x < 50 {
                raw.extend_from_slice(&[255, 0, 0, 255]);
            } else {
                raw.extend_from_slice(&[0, 255, 0, 255]);
            }
        }
    }
    let split = Pixels::from_straight_rgba(100, 60, &raw).expect("split pixels");
    let mut redact =
        Mark::begin(Brush::Redact, (48.0, 10.0), COLORS[0].color, Size::Medium).expect("redact");
    redact.extend((58.0, 25.0));

    let out = rasterize_marks(&split, &[redact], None).expect("redacted");
    assert_eq!(
        rgba_at(&out, 50, 2),
        [0, 255, 0, 255],
        "outside stays crisp"
    );
    let mixed = rgba_at(&out, 48, 15);
    for col in 48..53 {
        assert_eq!(rgba_at(&out, col, 15), mixed, "uniform 5px block");
    }
    assert!(
        mixed[0] > 50 && mixed[1] > 50,
        "block mixes red and green: {mixed:?}"
    );

    let white = solid_pixels(160, 80, [255, 255, 255, 255]);
    let step = Mark::step((30.0, 40.0), 1, COLORS[4].color, Size::Medium);
    let text = Mark::text((65.0, 20.0), "Hello", COLORS[0].color, Size::Large);
    let rendered = rasterize_marks(&white, &[step, text], None).expect("step and text");
    let straight = rendered.straight();

    let mut dark_badge = 0_usize;
    let mut white_digit = 0_usize;
    for y in 26..54 {
        for x in 16..44 {
            let p = rgba_at(&rendered, x, y);
            if p[0] < 60 && p[1] < 60 && p[2] < 60 {
                dark_badge += 1;
            } else if p[0] > 200 && p[1] > 200 && p[2] > 200 {
                let dist = (x as f32 - 30.0).hypot(y as f32 - 40.0);
                if dist < 10.0 {
                    white_digit += 1;
                }
            }
        }
    }
    assert!(dark_badge > 250, "step circle painted: {dark_badge}");
    assert!(
        white_digit > 5,
        "step number painted in contrasting ink: {white_digit}"
    );

    let mut text_pixels = 0_usize;
    for y in 18..65 {
        for x in 64..158 {
            let idx = (y * 160 + x) * 4;
            if straight[idx] > 180 && straight[idx + 1] < 120 {
                text_pixels += 1;
            }
        }
    }
    assert!(text_pixels > 20, "text glyph pixels painted: {text_pixels}");
}

#[test]
fn rasterize_applies_crop_and_rejects_invalid_inputs() {
    let source = solid_pixels(80, 60, [20, 40, 60, 255]);
    let mut doc = Document::new();
    let mut line = Mark::begin(Brush::Pen, (25.0, 20.0), COLORS[0].color, Size::Medium).expect("p");
    line.extend((45.0, 20.0));
    doc.push_mark(line);
    assert!(doc.set_crop(Some(CropRect::new(20.0, 10.0, 30.0, 25.0)), (80, 60)));

    let cropped = doc.rasterize(&source).expect("cropped");
    assert_eq!((cropped.width, cropped.height), (30, 25));
    assert_eq!(rgba_at(&cropped, 10, 10), [0xe6, 0x2d, 0x42, 255]);

    let direct_crop = crop_pixels(&source, CropRect::new(10.0, 10.0, 20.0, 15.0)).expect("crop");
    assert_eq!((direct_crop.width, direct_crop.height), (20, 15));

    let empty = Pixels {
        width: 0,
        height: 10,
        stride: 0,
        bytes: Vec::new(),
    };
    assert!(matches!(
        rasterize_marks(&empty, &[], None),
        Err(RasterError::EmptySource {
            width: 0,
            height: 10
        })
    ));

    let short = Pixels {
        width: 10,
        height: 10,
        stride: 40,
        bytes: vec![0; 12],
    };
    assert!(matches!(
        rasterize_marks(&short, &[], None),
        Err(RasterError::InvalidBuffer { .. })
    ));

    assert!(matches!(
        crop_pixels(&source, CropRect::new(f32::NAN, 0.0, 10.0, 10.0)),
        Err(RasterError::InvalidCrop { .. })
    ));

    assert_eq!(contrast_ink(COLORS[1].color), [0.11, 0.11, 0.11, 1.0]);
    assert_eq!(contrast_ink(COLORS[4].color), [1.0; 4]);
    for brush in Brush::ALL {
        let _view: crate::View<()> = brush_icon(brush, [1.0; 4]);
    }
    let _crop_view: crate::View<()> = crop_icon([1.0; 4]);
}
