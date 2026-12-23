use super::*;
use crate::gpu::testing::Gpu;

const SIZE: (i32, i32) = (320, 240);

fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let polynomial = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let value = 1.0 - polynomial * (-x * x).exp();
    value.copysign(x)
}

fn share(at: f64, (from, to): (f64, f64), deviation: f64) -> f64 {
    let below = |edge: f64| f64::midpoint(1.0, erf((edge - at) / (deviation * 2_f64.sqrt())));
    below(to) - below(from)
}

fn shadow(deviation: f64) -> Vec<u8> {
    let mut gpu = Gpu::any().expect("a GPU");
    let square = Rectangle::new((120, 80).into(), (80, 80).into());
    let inner = vec![Element::new(
        Id::new(),
        square,
        Draw::Solid([1.0, 0.0, 0.0, 1.0]),
    )];
    let look = Look {
        clip: None,
        blur: (0.0, 0.0),
        brightness: 1.0,
        saturation: 1.0,
        fade: [0.0; 4],
        shadows: vec![Cast {
            offset: (0.0, 0.0),
            deviation: (deviation, deviation),
            color: [0.0, 0.0, 0.0, 1.0],
        }],
        opacity: 1.0,
    };
    let whole = Rectangle::from_size(Size::from(SIZE));
    let elements = Layer::default()
        .elements(&mut gpu.renderer, inner, &look, (whole, false), "test")
        .expect("the layer draws");
    let cast = elements.into_iter().nth(1).expect("a shadow");
    let texture = gpu::texture(&mut gpu.renderer, "test", SIZE).expect("a texture");
    scene::draw_into(
        &mut gpu.renderer,
        &texture,
        vec![cast],
        Size::from(SIZE),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("drawn");
    crate::gpu::testing::read(&mut gpu.renderer, &texture, whole)
        .expect("read back")
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[3])
        .collect()
}

#[test]
fn a_shadow_is_the_gaussian_blur_of_its_shape_however_wide() {
    for deviation in [3.0, 12.0, 30.0] {
        let alpha = shadow(deviation);
        for (x, y) in [
            (160, 160),
            (160, 175),
            (160, 200),
            (100, 60),
            (210, 120),
            (160, 120),
        ] {
            let centre = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let expected = share(centre.0, (120.0, 200.0), deviation)
                * share(centre.1, (80.0, 160.0), deviation);
            let expected = (expected * 255.0).round() as i32;
            let seen = i32::from(alpha[(y * SIZE.0 + x) as usize]);
            assert!(
                (seen - expected).abs() <= 3,
                "deviation {deviation} at ({x}, {y}): {seen}, expected {expected}"
            );
        }
    }
}

#[test]
fn a_wide_blur_is_of_a_picture_halved_until_it_is_narrow_enough() {
    assert_eq!(halvings(MAX_DEVIATION), 0);
    assert_eq!(halvings(MAX_DEVIATION * 1.5), 1);
    assert_eq!(halvings(MAX_DEVIATION * 5.0), 3);
    // What the halvings and the drawing back blur by is taken off.
    let left = left(30.0, 2);
    let blurred = (left * 4.0).powi(2) + 15.0 / 12.0 + 16.0 / 6.0;
    assert!((blurred - 900.0).abs() < 1e-9, "{blurred}");
}

fn counts(elements: &[OutputElement]) -> Vec<(*const History, u64)> {
    elements
        .iter()
        .filter_map(|element| match &element.draw {
            Draw::Texture(sampled)
            | Draw::Effect {
                input: Input::Texture(sampled),
                ..
            } => sampled
                .content
                .as_ref()
                .map(|content| (Rc::as_ptr(&content.history), content.count)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_picture_is_drawn_again_only_when_what_is_in_it_changes() {
    let mut gpu = Gpu::any().expect("a GPU");
    let id = Id::new();
    let square = |x: i32| {
        vec![Element::new(
            id,
            Rectangle::new((x, 80).into(), (80, 80).into()),
            Draw::Solid([1.0, 0.0, 0.0, 1.0]),
        )]
    };
    let look = Look {
        clip: None,
        blur: (2.0, 2.0),
        brightness: 1.0,
        saturation: 1.0,
        fade: [0.0; 4],
        shadows: Vec::new(),
        opacity: 1.0,
    };
    let whole = Rectangle::from_size(Size::from(SIZE));
    let mut layer = Layer::default();
    let mut drawn = |layer: &mut Layer, x: i32, look: &Look| {
        let elements = layer
            .elements(&mut gpu.renderer, square(x), look, (whole, false), "test")
            .expect("the layer draws");
        (elements[0].geometry, counts(&elements))
    };
    let (first, before) = drawn(&mut layer, 120, &look);
    let (again, same) = drawn(&mut layer, 120, &look);
    assert_eq!((again, &same), (first, &before));
    // Moved whole, it is the same picture somewhere else.
    let (moved, after_move) = drawn(&mut layer, 140, &look);
    assert_eq!(moved.loc.x, first.loc.x + 20);
    assert_eq!(after_move, before);
    let wider = Look {
        blur: (4.0, 4.0),
        ..look
    };
    let (_, after) = drawn(&mut layer, 140, &wider);
    assert_ne!(after, before);
}

#[test]
fn a_picture_is_drawn_again_when_corners_switch_between_simple_and_continuous() {
    use crate::{geometry::Scale, rounded::RoundedRect};
    let mut gpu = Gpu::any().expect("a GPU");
    let id = Id::new();
    let rounded = || {
        vec![
            RoundedRect::new(
                id,
                Rectangle::new((100.0, 60.0).into(), (80.0, 80.0).into()),
                [1.0; 4],
                Radii::all(20.0),
                1.0,
            )
            .element(Scale::from(1.0)),
        ]
    };
    let look = Look {
        clip: Some((
            Rectangle::new((100.0, 60.0).into(), (80.0, 80.0).into()),
            Radii::all(20.0),
        )),
        blur: (2.0, 2.0),
        brightness: 1.0,
        saturation: 1.0,
        fade: [0.0; 4],
        shadows: Vec::new(),
        opacity: 1.0,
    };
    let whole = Rectangle::from_size(Size::from(SIZE));
    let mut layer = Layer::default();
    let first = counts(
        &layer
            .elements(&mut gpu.renderer, rounded(), &look, (whole, false), "test")
            .expect("the layer draws"),
    );
    let same = counts(
        &layer
            .elements(&mut gpu.renderer, rounded(), &look, (whole, false), "test")
            .expect("the layer draws"),
    );
    assert_eq!(same, first);
    gpu.renderer.simple_corners = true;
    let switched = counts(
        &layer
            .elements(&mut gpu.renderer, rounded(), &look, (whole, false), "test")
            .expect("the layer draws"),
    );
    assert_ne!(switched, first);
}

#[test]
fn a_rounded_group_scrolled_past_the_edge_draws_only_what_comes_into_sight() {
    let mut gpu = Gpu::any().expect("a GPU");
    let ids: Vec<Id> = (0..30).map(|_| Id::new()).collect();
    // A rounded column of rows 2000 pixels tall, most of it below.
    let column = |top: i32| {
        let rows: Vec<OutputElement> = ids
            .iter()
            .enumerate()
            .map(|(row, &id)| {
                let shade = row as f32 / 30.0;
                Element::new(
                    id,
                    Rectangle::new(
                        (20, top + i32::try_from(row).unwrap() * 66).into(),
                        (280, 60).into(),
                    ),
                    Draw::Solid([shade, 0.0, 1.0 - shade, 1.0]),
                )
            })
            .collect();
        let shape = Rectangle::new((20.0, f64::from(top)).into(), (280.0, 1980.0).into());
        let look = Look {
            clip: Some((shape, Radii::all(12.0))),
            blur: (0.0, 0.0),
            brightness: 1.0,
            saturation: 1.0,
            fade: [0.0; 4],
            shadows: Vec::new(),
            opacity: 1.0,
        };
        (rows, look)
    };
    let whole = Rectangle::from_size(Size::from(SIZE));
    let mut layer = Layer::default();
    let mut pictures = Vec::new();
    for step in 0..12 {
        let (rows, look) = column(100 - step * 8);
        let elements = layer
            .tiled(
                &mut gpu.renderer,
                &rows,
                &look,
                ((20, 100 - step * 8).into(), whole),
                None,
            )
            .expect("the layer draws");
        pictures.push(counts(&elements));
    }
    // Moved by whole pixels, what was drawn is shown from where it was
    // drawn; a picture is drawn only where more of the column shows.
    let drawn_again: usize = pictures
        .windows(2)
        .map(|pair| {
            pair[1]
                .iter()
                .filter(|seen| !pair[0].contains(seen))
                .count()
        })
        .sum();
    assert!(
        drawn_again <= 1,
        "{drawn_again} pictures drawn again in 11 steps"
    );
}

#[test]
fn content_scrolled_within_a_still_clip_is_shown_from_the_tiles_it_was_drawn_in() {
    let mut gpu = Gpu::any().expect("a GPU");
    let ids: Vec<Id> = (0..30).map(|_| Id::new()).collect();
    // Rows 2000 pixels tall scrolled up through a still view, faded at
    // its top and bottom.
    let view = Rectangle::<f64, Physical>::new((20.0, 40.0).into(), (280.0, 600.0).into());
    let look = Look {
        clip: Some((view, Radii::all(0.0))),
        blur: (0.0, 0.0),
        brightness: 1.0,
        saturation: 1.0,
        fade: [0.0, 0.0, 24.0, 24.0],
        shadows: Vec::new(),
        opacity: 1.0,
    };
    let rows = |top: i32| -> Vec<OutputElement> {
        ids.iter()
            .enumerate()
            .map(|(row, &id)| {
                let shade = row as f32 / 30.0;
                Element::new(
                    id,
                    Rectangle::new(
                        (20, top + i32::try_from(row).unwrap() * 66).into(),
                        (280, 60).into(),
                    ),
                    Draw::Solid([shade, 0.0, 1.0 - shade, 1.0]),
                )
            })
            .collect()
    };
    let whole = Rectangle::from_size(Size::from(SIZE));
    let mut layer = Layer::default();
    let mut pictures = Vec::new();
    for step in 0..12 {
        let top = 40 - step * 8;
        let elements = layer
            .tiled(
                &mut gpu.renderer,
                &rows(top),
                &look,
                ((20, top).into(), whole),
                None,
            )
            .expect("the layer draws");
        for element in &elements {
            let area = element.area().expect("a tile shows");
            assert!(
                area.intersection(whole_pixels(view)) == Some(area),
                "{area:?} is cut to the view"
            );
        }
        pictures.push(counts(&elements));
    }
    let drawn_again: usize = pictures
        .windows(2)
        .map(|pair| {
            pair[1]
                .iter()
                .filter(|seen| !pair[0].contains(seen))
                .count()
        })
        .sum();
    assert!(
        drawn_again <= 1,
        "{drawn_again} pictures drawn again in 11 steps"
    );
}

#[test]
fn extreme_blur_deviation_caps_halvings_and_bounds_area() {
    for deviation in [1.0e11, f64::INFINITY] {
        let level = halvings(deviation);
        assert!(
            1_i32.checked_shl(level).is_some_and(|texel| texel > 0),
            "halvings({deviation}) = {level} overflows i32 texel"
        );
    }
    assert_eq!(halvings(f64::NAN), 0);

    let square = Element::new(
        Id::new(),
        Rectangle::new((100, 80).into(), (40, 40).into()),
        Draw::Solid([1.0; 4]),
    );
    let look = Look {
        clip: None,
        blur: (1.0e11, 1.0e11),
        brightness: 1.0,
        saturation: 1.0,
        fade: [0.0; 4],
        shadows: Vec::new(),
        opacity: 1.0,
    };
    let bounds = Rectangle::from_size(Size::from(SIZE));
    let sized = area(&[square], &look, bounds).expect("visible blurred area");
    let texel = 1_i32 << look.halvings();
    assert!(texel > 0);
    assert!(sized.size.w > 0 && sized.size.h > 0);
    assert_eq!(sized.size.w % texel, 0);
    assert_eq!(sized.size.h % texel, 0);
}

#[test]
fn tiled_resize_reuses_edge_tile_textures_across_step_buckets() {
    let mut gpu = Gpu::any().expect("a GPU");
    let id = Id::new();
    let bounds = Rectangle::from_size(Size::from((1200, 900)));
    let mut layer = Layer::default();
    let mut prev_ids: HashSet<Id> = HashSet::default();
    let mut reallocs = 0usize;

    for step in 0..=60 {
        let width = 700 + step * 5;
        let height = 560 + step * 3;
        let view = Rectangle::<f64, Physical>::new(
            (0.0, 50.0).into(),
            (f64::from(width), f64::from(height - 50)).into(),
        );
        let look = Look {
            clip: Some((view, Radii::all(0.0))),
            blur: (0.0, 0.0),
            brightness: 1.0,
            saturation: 1.0,
            fade: [0.0, 0.0, 16.0, 16.0],
            shadows: Vec::new(),
            opacity: 1.0,
        };
        let rows = vec![Element::new(
            id,
            Rectangle::new((24, 66).into(), (width - 48, height - 80).into()),
            Draw::Solid([0.2, 0.3, 0.4, 1.0]),
        )];
        let drawn = layer
            .tiled(
                &mut gpu.renderer,
                &rows,
                &look,
                ((0, 50).into(), bounds),
                None,
            )
            .expect("the layer draws");
        let cur_ids: HashSet<Id> = drawn.iter().map(|e| e.id).collect();
        for element in &drawn {
            let area = element.area().expect("a tile shows");
            assert_eq!(
                area.intersection(whole_pixels(view)),
                Some(area),
                "quantized tile element must remain clipped to cut"
            );
        }
        if step > 0 {
            reallocs += cur_ids.iter().filter(|id| !prev_ids.contains(id)).count();
        }
        prev_ids = cur_ids;
    }
    assert!(
        reallocs <= 10,
        "60-frame resize should reuse quantized edge tiles with <= 10 reallocations, got {reallocs}"
    );
}

#[test]
fn shown_tile_propagates_opaque_regions_clipped_away_from_fade_and_corners() {
    let mut gpu = Gpu::any().expect("a GPU");
    let bounds = Rectangle::from_size(Size::from((600, 600)));
    let view = Rectangle::<f64, Physical>::new((0.0, 0.0).into(), (512.0, 512.0).into());
    let look = Look {
        clip: Some((view, Radii::all(20.0))),
        blur: (0.0, 0.0),
        brightness: 1.0,
        saturation: 1.0,
        fade: [0.0, 0.0, 16.0, 0.0],
        shadows: Vec::new(),
        opacity: 1.0,
    };
    let mut card = Element::new(
        Id::new(),
        Rectangle::new((0, 0).into(), (512, 512).into()),
        Draw::Solid([0.2, 0.25, 0.3, 1.0]),
    );
    card.opaque = vec![card.geometry];
    let mut layer = Layer::default();
    let drawn = layer
        .tiled(
            &mut gpu.renderer,
            &[card],
            &look,
            ((0, 0).into(), bounds),
            None,
        )
        .expect("tiled draw");
    assert_eq!(drawn.len(), 1);
    assert!(
        !drawn[0].opaque.is_empty(),
        "opaque tile content must mark shown_tile opaque inside uncut clip"
    );
    assert!(
        drawn[0].opaque.iter().all(|rect| rect.loc.y >= 16),
        "opaque region must exclude the 16 px top fade strip: {:?}",
        drawn[0].opaque
    );
    assert!(
        !drawn[0].opaque.iter().any(|rect| rect.contains((5, 20))),
        "opaque region must exclude rounded corners: {:?}",
        drawn[0].opaque
    );
}
