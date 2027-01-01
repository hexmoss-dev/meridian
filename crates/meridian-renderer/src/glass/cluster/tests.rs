use super::*;
use crate::{
    geometry::{Logical, Scale, Size},
    gpu::programs::{box_shadow, rounded_rect, rounded_texture},
    rounded::{Radii, RoundedRect},
    scene::{Id, Input},
};

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

fn solid(area: Rectangle<i32, Physical>, color: [f32; 4]) -> OutputElement {
    OutputElement::new(Id::new(), area, Draw::Solid(color))
}

fn shadow_element(area: Rectangle<i32, Physical>) -> OutputElement {
    let params = box_shadow::Params {
        color: [0.0, 0.0, 0.0, 0.2],
        area: [area.size.w as f32, area.size.h as f32],
        shape_origin: [0.0, 0.0],
        shape_size: [area.size.w as f32, area.size.h as f32],
        shape_radii: [0.0; 4],
        cast_origin: [0.0, 0.0],
        cast_size: [area.size.w as f32, area.size.h as f32],
        cast_radii: [0.0; 4],
        deviation: [4.0, 4.0],
        inset: 0.0,
    };
    OutputElement::new(
        Id::new(),
        area,
        Draw::effect(
            &box_shadow::SHADER,
            &params,
            Input::Space {
                src: Rectangle::from_size((1.0, 1.0).into()),
                size: Size::from((1, 1)),
            },
        ),
    )
}

#[test]
fn pixels_multiplies_in_64_bits() {
    assert_eq!(pixels(rect(0, 0, 100_000, 100_000)), 10_000_000_000);
}

#[test]
fn composite_over_blends_premultiplied_layers() {
    let top = [0.5, 0.0, 0.0, 0.5];
    let bottom = [0.0, 0.4, 0.8, 1.0];
    let blended = composite_over(top, bottom);
    assert!((blended[0] - 0.5).abs() < 1e-6);
    assert!((blended[1] - 0.2).abs() < 1e-6);
    assert!((blended[2] - 0.4).abs() < 1e-6);
    assert!((blended[3] - 1.0).abs() < 1e-6);
}

#[test]
fn uniform_solid_below_composites_layers_and_enforces_limits() {
    let needed = rect(50, 50, 100, 60);
    let cover = rect(0, 0, 300, 200);
    let base = RoundedRect::new(
        Id::new(),
        Rectangle::<f64, Logical>::new((0.0, 0.0).into(), (300.0, 200.0).into()),
        [0.2, 0.4, 0.6, 1.0],
        Radii::all(12.0),
        1.0,
    )
    .element(Scale::from(1.0));
    let mut wash = solid(cover, [1.0, 0.0, 0.0, 1.0]);
    wash.alpha = 0.5;
    let combined = uniform_solid_below(&[wash, base.clone()], needed, [0.0; 4]).expect("uniform");
    assert!((combined[0] - 0.6).abs() < 1e-5);
    assert!((combined[1] - 0.2).abs() < 1e-5);
    assert!((combined[2] - 0.3).abs() < 1e-5);

    let mut too_many = Vec::with_capacity(MAX_SOLID_LAYERS + 2);
    for _ in 0..=MAX_SOLID_LAYERS {
        let mut layer = solid(cover, [0.1, 0.1, 0.1, 0.1]);
        layer.alpha = 0.5;
        too_many.push(layer);
    }
    too_many.push(base);
    assert_eq!(uniform_solid_below(&too_many, needed, [0.0; 4]), None);
    assert_eq!(
        uniform_solid_below(&[], needed, [0.3, 0.3, 0.3, 1.0]),
        Some([0.3, 0.3, 0.3, 1.0])
    );
    assert_eq!(uniform_solid_below(&[], needed, [0.0; 4]), None);
}

#[test]
fn uniform_element_fill_rejects_holes_and_partial_coverage() {
    let needed = rect(50, 50, 100, 60);
    let cover = rect(0, 0, 300, 200);
    let mut holed = solid(cover, [0.2, 0.3, 0.4, 1.0]);
    holed.hole = Some(rect(60, 60, 20, 20));
    assert_eq!(uniform_element_fill(&holed, cover, needed), None);

    let partial = rect(0, 0, 100, 200);
    assert_eq!(
        uniform_element_fill(&solid(partial, [0.2, 0.3, 0.4, 1.0]), partial, needed),
        None
    );
}

#[test]
fn efficient_merge_accepts_compact_and_band_pairs_and_rejects_sparse_corners() {
    assert!(efficient_merge(rect(0, 0, 100, 50), rect(100, 0, 100, 50)));
    assert!(efficient_merge(rect(0, 0, 100, 50), rect(120, 0, 100, 50)));
    assert!(!efficient_merge(rect(0, 0, 40, 40), rect(400, 400, 40, 40)));
}

#[test]
fn band_layer_predicates_classify_fills_pictures_and_shadows() {
    let area = rect(0, 0, 100, 40);
    let mut translucent = solid(area, [0.2, 0.2, 0.2, 0.5]);
    assert!(is_translucent_band_fill(&translucent));
    assert!(!is_pictured_band_layer(&translucent));
    translucent.opaque.push(area);
    assert!(!is_translucent_band_fill(&translucent));

    let rounded_fill = OutputElement::new(
        Id::new(),
        area,
        Draw::effect(
            &rounded_rect::SHADER,
            &rounded_rect::Params {
                color: [1.0; 4],
                bottom: [1.0; 4],
                direction: [0.0, 1.0],
                shape_size: [100.0, 40.0],
                radii: [8.0; 4],
                hollow: 0.0,
                inset: [0.0; 4],
                inner_radii: [0.0; 4],
            },
            Input::Space {
                src: Rectangle::from_size((1.0, 1.0).into()),
                size: Size::from((1, 1)),
            },
        ),
    );
    assert!(is_translucent_band_fill(&rounded_fill));
    assert!(!is_pictured_band_layer(&rounded_fill));

    let rounded_tex = OutputElement::new(
        Id::new(),
        area,
        Draw::effect(
            &rounded_texture::SHADER,
            &rounded_texture::Params {
                to_shape: glam::Mat3::IDENTITY.to_cols_array_2d(),
                shape_size: [100.0, 40.0],
                radii: [8.0; 4],
                fade: [0.0; 4],
            },
            Input::Space {
                src: Rectangle::from_size((1.0, 1.0).into()),
                size: Size::from((1, 1)),
            },
        ),
    );
    assert!(is_pictured_band_layer(&rounded_tex));
    assert!(!is_translucent_band_fill(&rounded_tex));

    let elements = [
        shadow_element(area),
        shadow_element(area),
        solid(area, [0.0; 4]),
    ];
    assert!(is_member_shadow(
        0,
        &elements[0],
        &elements,
        [2].into_iter()
    ));
    assert!(!is_member_shadow(
        2,
        &elements[2],
        &elements,
        [2].into_iter()
    ));
}

#[test]
fn cut_band_slice_accepts_strips_hairlines_and_corners() {
    let band = rect(100, 100, 400, 60);
    assert!(is_cut_band_slice(band, band, true, || false));
    assert!(is_cut_band_slice(
        rect(100, 100, 400, 20),
        band,
        true,
        || { true }
    ));
    assert!(is_cut_band_slice(
        rect(100, 158, 400, 2),
        band,
        true,
        || { false }
    ));
    assert!(is_cut_band_slice(
        rect(200, 130, 120, 2),
        band,
        true,
        || { false }
    ));
    assert!(!is_cut_band_slice(
        rect(200, 130, 120, 2),
        band,
        true,
        || { true }
    ));
    assert!(is_cut_band_slice(
        rect(100, 100, 16, 16),
        band,
        false,
        || { false }
    ));
    assert!(!is_cut_band_slice(
        rect(200, 120, 16, 16),
        band,
        false,
        || false
    ));
    assert!(!is_cut_band_slice(
        rect(90, 100, 20, 20),
        band,
        true,
        || { false }
    ));
}
