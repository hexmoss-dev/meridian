use meridian_renderer::{
    canvas::GlassPane,
    geometry::{Physical, Point, Rectangle, Scale, Size},
    glass::pane::{Contrast, Placed, Shape},
    rounded::{Radii, RoundedRect},
    scene::{Draw, Id},
};

use super::super::fallback::apply_fallback_panes_with_look;
use crate::{render::OutputElement, settings::Look};

fn glass_pane(
    id: Id,
    rect: Rectangle<f64, Physical>,
    radii: [f64; 4],
    contrast: Contrast,
    frost: u32,
) -> GlassPane {
    GlassPane {
        id,
        placed: Placed {
            rect,
            radii,
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        },
        shape: Shape {
            rect: rect.to_logical(Scale::from(1.0)).to_i32_round(),
            radii: radii.map(|r| r.round() as i32),
            opacity: 1.0,
        },
        contrast,
        frost,
        behind_window: false,
        clip: None,
        skip_below: 0,
        room: None,
    }
}

fn empty_marker(
    id: Id,
    loc: (i32, i32),
    alpha: f32,
    clip: Option<Rectangle<i32, Physical>>,
) -> OutputElement {
    let mut el = OutputElement::new(
        id,
        Rectangle::new(Point::from(loc), Size::from((0, 0))),
        Draw::Solid([0.0; 4]),
    );
    el.alpha = alpha;
    if let Some(cut) = clip {
        el.clip_to(cut);
    }
    el
}

#[test]
fn unfrosted_canvas_glass_panes_receive_opaque_polarity_matched_fallback_and_fuse_tint() {
    let look = Look {
        dark: false,
        ..Look::default()
    };
    let dark_id = Id::new();
    let light_id = Id::new();
    let lens_id = Id::new();
    let clipped_id = Id::new();

    let dark_rect = Rectangle::new(Point::from((20.0, 200.0)), Size::from((300.0, 44.0)));
    let light_rect = Rectangle::new(Point::from((20.0, 100.0)), Size::from((200.0, 44.0)));
    let lens_rect = Rectangle::new(Point::from((40.0, 40.0)), Size::from((28.0, 28.0)));
    let clipped_rect = Rectangle::new(Point::from((20.0, 400.0)), Size::from((120.0, 40.0)));

    let panes = vec![
        glass_pane(dark_id, dark_rect, [22.0; 4], Contrast::AdaptiveDark, 3),
        glass_pane(light_id, light_rect, [22.0; 4], Contrast::Adaptive, 3),
        glass_pane(lens_id, lens_rect, [14.0; 4], Contrast::Clear, 0),
        glass_pane(clipped_id, clipped_rect, [12.0; 4], Contrast::Dark, 2),
    ];

    let light_tint = RoundedRect::new(
        Id::new(),
        light_rect.to_logical(Scale::from(1.0)),
        [0.0675, 0.0675, 0.0675, 0.0675],
        Radii::all(22.0),
        1.0,
    )
    .element(Scale::from(1.0));
    let clip = Rectangle::new(Point::from((0, 0)), Size::from((360, 260)));

    let mut elements = vec![
        empty_marker(dark_id, (20, 200), 1.0, Some(clip)),
        light_tint,
        empty_marker(light_id, (20, 100), 1.0, None),
        empty_marker(lens_id, (40, 40), 1.0, None),
        empty_marker(clipped_id, (20, 400), 1.0, Some(clip)),
    ];

    apply_fallback_panes_with_look(&panes, &look, &mut elements);

    // Dark-polarity bottom bar gets an opaque dark fallback even when desktop look is light.
    assert_eq!(elements[0].geometry.size, Size::from((300, 44)));
    assert_ne!(elements[0].opaque.len(), 0);
    assert_eq!(elements[0].clip, Some(clip));
    let dark_color = meridian_renderer::rounded::uniform_rounded_fill_with_radii(&elements[0].draw)
        .expect("dark rounded fallback")
        .0;
    assert!(
        dark_color[0] < 0.3 && (dark_color[3] - 1.0).abs() < 1e-4,
        "AdaptiveDark pane must resolve to opaque dark fallback, got {dark_color:?}"
    );

    // Light-polarity pane absorbs its preceding translucent crystal tint into one opaque fill.
    assert_eq!(elements[1].geometry.size, Size::from((0, 0)));
    assert_eq!(elements[1].alpha, 0.0);
    assert_eq!(elements[2].geometry.size, Size::from((200, 44)));
    assert_ne!(elements[2].opaque.len(), 0);
    let light_color =
        meridian_renderer::rounded::uniform_rounded_fill_with_radii(&elements[2].draw)
            .expect("light rounded fallback")
            .0;
    assert!(
        light_color[0] > 0.7 && (light_color[3] - 1.0).abs() < 1e-4,
        "Adaptive light pane must resolve to opaque light fallback, got {light_color:?}"
    );

    // Clear optical drag lens (frost == 0) is left untouched.
    assert_eq!(elements[3].geometry.size, Size::from((0, 0)));

    // Completely clipped-out pane is skipped.
    assert_eq!(elements[4].geometry.size, Size::from((0, 0)));
}
