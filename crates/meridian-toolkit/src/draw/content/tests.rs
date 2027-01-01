use super::*;

#[test]
fn frame_fit_contain_accounts_for_quarter_turn_axis_swap() {
    let place = Place {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 800.0,
    };
    // 1920x1080 landscape sensor rotated 90 degrees -> 1080x1920 portrait aspect.
    let (src, dst) = live_placement(
        (1920, 1080),
        place,
        (400.0, 800.0),
        1.0,
        view::FrameFit::Contain,
        Transform::_90,
    );
    assert!((src.width - 1920.0).abs() <= 0.01);
    assert!((src.height - 1080.0).abs() <= 0.01);
    assert!((dst.width - 400.0).abs() <= 0.01);
    assert!((dst.height - 711.0).abs() <= 1.0, "height {}", dst.height);
    assert!(dst.x.abs() <= 0.01);
    assert!((dst.y - 44.0).abs() <= 1.0, "y {}", dst.y);

    // Same buffer unrotated in 400x800 fits width 400 -> height 225, vertically centered.
    let (_, flat_dst) = live_placement(
        (1920, 1080),
        place,
        (400.0, 800.0),
        1.0,
        view::FrameFit::Contain,
        Transform::Normal,
    );
    assert!((flat_dst.width - 400.0).abs() <= 0.01);
    assert!((flat_dst.height - 225.0).abs() <= 0.01);
    assert!(flat_dst.x.abs() <= 0.01);
    assert!((flat_dst.y - 288.0).abs() <= 1.0, "y {}", flat_dst.y);
}

#[test]
fn styled_glyphs_attribute_negative_offset_combining_and_boundary_glyphs_by_cluster() {
    let mut typesetter = meridian_text::Typesetter::default();
    let text = "ae\u{0301}bc";
    let mut set = typesetter.set(text, &meridian_text::Font::BODY, None);
    assert!(!set.runs.is_empty());

    // Simulate negative HarfBuzz x-offset on the second cluster ("e\u{0301}") and
    // 1-ULP boundary drift on the third cluster ("b").
    let accent_spot = set
        .spots
        .iter()
        .find(|spot| spot.text == (1..4))
        .expect("combining cluster spot")
        .clone();
    let b_spot = set
        .spots
        .iter()
        .find(|spot| spot.text == (4..5))
        .expect("b spot")
        .clone();

    let mut moved_accent = false;
    let mut moved_b = false;
    for run in &mut set.runs {
        for glyph in &mut run.glyphs {
            if !moved_accent && glyph.x >= accent_spot.left && glyph.x < accent_spot.right {
                glyph.x = accent_spot.left - 1.5;
                moved_accent = true;
            } else if !moved_b && glyph.x >= b_spot.left && glyph.x < b_spot.right {
                glyph.x = b_spot.left.next_down();
                moved_b = true;
            }
        }
    }
    assert!(moved_accent && moved_b);

    let red = [1.0, 0.0, 0.0, 1.0];
    let green = [0.0, 1.0, 0.0, 1.0];
    let blue = [0.0, 0.0, 1.0, 1.0];
    let base = [0.0, 0.0, 0.0, 1.0];
    let spans = vec![
        view::TextSpan::new(0..1).color(red),
        view::TextSpan::new(1..4).color(green),
        view::TextSpan::new(4..5).color(blue),
    ];

    let mut fonts = crate::draw::Unnamed;
    let mut pictures = crate::draw::Framed;
    let mut ids = crate::draw::Ids::default();
    let mut edits = Vec::new();
    let mut drawing = Drawing {
        typesetter: &mut typesetter,
        fonts: &mut fonts,
        pictures: &mut pictures,
        ids: &mut ids,
        edits: &mut edits,
        signals: [base; 3],
        foreground: base,
        ground: [1.0, 1.0, 1.0, 1.0],
        focus_ring: (base, 1.0),
        selection: base,
        link: blue,
        default_link: blue,
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: false,
        leaving: crate::draw::Leaving::Allowed,
        mode: crate::draw::DrawMode::default(),
        scale: 1.0,
        now: std::time::Instant::now(),
        blinks_until: None,
        surface: None,
    };

    let nodes = drawing.styled_glyphs(&set, Point::default(), base, &[], &spans, 1.0);
    let count_color = |target: Color| -> usize {
        let key = target.map(f32::to_bits);
        nodes
            .iter()
            .filter_map(|node| match node {
                NodeData::Text(t) if t.color.map(f32::to_bits) == key => Some(t.glyphs.len()),
                _ => None,
            })
            .sum()
    };

    // "a" has 1 glyph (red), "e\u{0301}" has >=1 glyph (green), "b" has 1 glyph (blue), "c" has 1 glyph (base).
    assert_eq!(count_color(red), 1, "only 'a' belongs in red span");
    assert!(
        count_color(green) >= 1,
        "combining cluster with negative x-offset must stay in green span"
    );
    assert_eq!(
        count_color(blue),
        1,
        "1-ULP boundary glyph 'b' must stay in blue span"
    );
    assert_eq!(count_color(base), 1, "only 'c' belongs in base color");
}

#[test]
fn field_highlights_skip_dotted_secrets_and_shift_past_ime_preedit() {
    use crate::entry::{Composed, Field, Preedit, Secret};

    let mut typesetter = meridian_text::Typesetter::default();
    let base = [0.0, 0.0, 0.0, 1.0];
    let mut fonts = crate::draw::Unnamed;
    let mut pictures = crate::draw::Framed;
    let mut ids = crate::draw::Ids::default();
    let mut edits = Vec::new();
    let mut drawing = Drawing {
        typesetter: &mut typesetter,
        fonts: &mut fonts,
        pictures: &mut pictures,
        ids: &mut ids,
        edits: &mut edits,
        signals: [base; 3],
        foreground: base,
        ground: [1.0, 1.0, 1.0, 1.0],
        focus_ring: (base, 1.0),
        selection: base,
        link: base,
        default_link: base,
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: false,
        leaving: crate::draw::Leaving::Allowed,
        mode: crate::draw::DrawMode::default(),
        scale: 1.0,
        now: std::time::Instant::now(),
        blinks_until: None,
        surface: None,
    };

    let band = FieldBand {
        top: 0.0,
        height: 100.0,
        clip: None,
    };

    let mut secret = Field::new(
        Secret::from("secret"),
        true,
        String::new(),
        meridian_text::Font::BODY,
    );
    secret.highlights.push(0..4);
    let mut secret_nodes = Vec::new();
    drawing.field_highlights(&mut secret, Point::default(), &band, &mut secret_nodes);
    assert!(
        secret_nodes.is_empty(),
        "masked secret fields must not draw raw byte-offset highlights"
    );

    let mut plain = Field::new(
        Secret::from("ab cd"),
        false,
        String::new(),
        meridian_text::Font::BODY,
    );
    plain.anchor = 0;
    plain.caret = 0;
    plain.highlights.push(3..5);
    let mut before_nodes = Vec::new();
    drawing.field_highlights(&mut plain, Point::default(), &band, &mut before_nodes);
    let x_before = match before_nodes.first() {
        Some(NodeData::Rectangle(rect)) => rect.rect.x,
        other => panic!("expected highlight rect, got {other:?}"),
    };

    plain.compose(Composed {
        preedit: Some(Preedit {
            text: Secret::from("WWWW"),
            caret: Some(4..4),
        }),
        ..Composed::default()
    });
    let mut after_nodes = Vec::new();
    drawing.field_highlights(&mut plain, Point::default(), &band, &mut after_nodes);
    let x_after = match after_nodes.first() {
        Some(NodeData::Rectangle(rect)) => rect.rect.x,
        other => panic!("expected highlight rect after preedit, got {other:?}"),
    };
    assert!(
        x_after > x_before + 10.0,
        "highlight after caret must shift right past preedit ({x_after} vs {x_before})"
    );
}

#[test]
fn compose_transform_matches_sequential_point_mapping_for_all_64_pairs() {
    use crate::view::Pictured;

    const ALL: [Transform; 8] = [
        Transform::Normal,
        Transform::_90,
        Transform::_180,
        Transform::_270,
        Transform::Flipped,
        Transform::Flipped90,
        Transform::Flipped180,
        Transform::Flipped270,
    ];

    let apply =
        |t: Transform, (x, y): (i32, i32), (w, h): (i32, i32)| -> ((i32, i32), (i32, i32)) {
            let size = if t.swaps_axes() { (h, w) } else { (w, h) };
            let point = match t {
                Transform::Normal => (x, y),
                Transform::_90 => (h - y, x),
                Transform::_180 => (w - x, h - y),
                Transform::_270 => (y, w - x),
                Transform::Flipped => (w - x, y),
                Transform::Flipped90 => (y, x),
                Transform::Flipped180 => (x, h - y),
                Transform::Flipped270 => (h - y, w - x),
            };
            (point, size)
        };

    for first in ALL {
        for then in ALL {
            let composed = Pictured::compose_transform(first, then);
            for (x, y) in [(1, 0), (4, 1), (2, 2), (0, 3)] {
                let (mid_pt, mid_sz) = apply(first, (x, y), (5, 3));
                let (seq_pt, seq_sz) = apply(then, mid_pt, mid_sz);
                let (direct_pt, direct_sz) = apply(composed, (x, y), (5, 3));
                assert_eq!(
                    (direct_pt, direct_sz),
                    (seq_pt, seq_sz),
                    "compose({first:?}, {then:?}) = {composed:?} failed at ({x}, {y})"
                );
            }
        }
    }
}

#[test]
fn drawing_picture_composes_per_frame_and_view_transforms() {
    use meridian_canvas::ImageId;

    use crate::{
        image::FrameSink,
        view::{Look, Pictured},
    };

    let mut typesetter = meridian_text::Typesetter::default();
    let base = [0.0, 0.0, 0.0, 1.0];
    let mut fonts = crate::draw::Unnamed;
    let mut pictures = crate::draw::Framed;
    let mut ids = crate::draw::Ids::default();
    let mut edits = Vec::new();
    let mut drawing = Drawing {
        typesetter: &mut typesetter,
        fonts: &mut fonts,
        pictures: &mut pictures,
        ids: &mut ids,
        edits: &mut edits,
        signals: [base; 3],
        foreground: base,
        ground: [1.0, 1.0, 1.0, 1.0],
        focus_ring: (base, 1.0),
        selection: base,
        link: base,
        default_link: base,
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: false,
        leaving: crate::draw::Leaving::Allowed,
        mode: crate::draw::DrawMode::default(),
        scale: 1.0,
        now: std::time::Instant::now(),
        blinks_until: None,
        surface: None,
    };

    let place = Place {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 800.0,
    };
    let sink = FrameSink::headless();
    sink.set_test_frame(ImageId(7), (1920, 1080), Transform::_90);

    // Per-frame _90 composed with view-level Flipped yields Flipped90 with portrait bounds.
    let mirrored = Pictured::Live {
        sink: sink.clone(),
        fit: view::FrameFit::Contain,
        transform: Transform::Flipped,
        measured: None,
    };
    let nodes = drawing.picture(&mirrored, &Look::default(), place);
    let Some(NodeData::Image(img)) = nodes.first() else {
        panic!("expected image node, got {nodes:?}");
    };
    assert_eq!(img.image, ImageId(7));
    assert_eq!(img.transform, Transform::Flipped90);
    assert!((img.rect.width - 400.0).abs() <= 0.01);
    assert!((img.rect.height - 711.0).abs() <= 1.0);

    // Per-frame _90 composed with view-level _270 cancels back to Normal (landscape bounds).
    let canceled = Pictured::Live {
        sink,
        fit: view::FrameFit::Contain,
        transform: Transform::_270,
        measured: None,
    };
    let nodes = drawing.picture(&canceled, &Look::default(), place);
    let Some(NodeData::Image(img)) = nodes.first() else {
        panic!("expected image node, got {nodes:?}");
    };
    assert_eq!(img.transform, Transform::Normal);
    assert!((img.rect.width - 400.0).abs() <= 0.01);
    assert!((img.rect.height - 225.0).abs() <= 0.01);
}
