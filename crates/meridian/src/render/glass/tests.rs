mod atlas;
mod backdrop;
mod baking;
mod clustering;
mod fallback;
mod panels;
mod panels_adaptive;
mod resize;

use super::*;

fn intra_window_found(
    index: usize,
    behind_end: usize,
    rect: Rectangle<i32, Physical>,
    within: Rectangle<i32, Physical>,
    scale: f64,
) -> Found {
    Found {
        index,
        behind: index + 1,
        skip_below: 0,
        behind_end: Some(behind_end),
        behind_window: false,
        glass: Glass {
            shapes: Vec::new(),
            contrast: Contrast::Light,
            frost: 3,
            bends: true,
        },
        placed: vec![Placed {
            rect: rect.to_f64(),
            radii: [20.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale,
            at_edge: [false; 4],
        }],
        room: None,
        within: Some(within),
        clip: None,
        app: true,
        content_stamp: None,
        stretched: false,
        resizing: false,
        surface_alpha: 1.0,
        min_backdrop: None,
    }
}

fn docked_band_found(
    index: usize,
    behind_end: usize,
    band_rect: Rectangle<i32, Physical>,
    win_rect: Rectangle<i32, Physical>,
    scale: f64,
) -> Found {
    let mut found = intra_window_found(index, behind_end, band_rect, win_rect, scale);
    found.glass.contrast = Contrast::None;
    found.placed[0].fade = 0.0;
    found.placed[0].at_edge = [true; 4];
    found
}

#[test]
fn element_index_map_reuses_panes_scratch_and_preserves_first_index() {
    let rect = Rectangle::from_size((10, 10).into());
    let make = |id: Id| OutputElement::new(id, rect, Draw::Solid([0.0; 4]));
    let (id_a, id_b, id_c, id_d) = (Id::new(), Id::new(), Id::new(), Id::new());
    let mut panes = Panes::default();

    let first_frame = [make(id_a), make(id_b), make(id_a), make(id_c)];
    fill_element_index_map(&first_frame, &mut panes.index_by_id);
    assert_eq!(panes.index_by_id.len(), 3);
    assert_eq!(panes.index_by_id.get(&id_a), Some(&0));
    assert_eq!(panes.index_by_id.get(&id_b), Some(&1));
    assert_eq!(panes.index_by_id.get(&id_c), Some(&3));
    let warm_capacity = panes.index_by_id.capacity();
    assert!(warm_capacity >= 3);

    let second_frame = [make(id_d), make(id_b)];
    fill_element_index_map(&second_frame, &mut panes.index_by_id);
    assert_eq!(panes.index_by_id.len(), 2);
    assert_eq!(panes.index_by_id.get(&id_a), None);
    assert_eq!(panes.index_by_id.get(&id_c), None);
    assert_eq!(panes.index_by_id.get(&id_d), Some(&0));
    assert_eq!(panes.index_by_id.get(&id_b), Some(&1));
    assert_eq!(panes.index_by_id.capacity(), warm_capacity);
}

fn pill_drop_shadow(rect: Rectangle<i32, Physical>) -> OutputElement {
    let params = box_shadow::Params {
        color: [0.0, 0.0, 0.0, 0.11],
        area: [100.0, 56.0],
        shape_origin: [10.0, 10.0],
        shape_size: [80.0, 36.0],
        shape_radii: [18.0; 4],
        cast_origin: [10.0, 12.0],
        cast_size: [80.0, 36.0],
        cast_radii: [18.0; 4],
        deviation: [4.0, 4.0],
        inset: 0.0,
    };
    OutputElement::new(
        Id::new(),
        grown(rect, 10),
        Draw::effect(
            &box_shadow::SHADER,
            &params,
            crate::scene::Input::Space {
                src: Rectangle::from_size((1.0, 1.0).into()),
                size: Size::from((1, 1)),
            },
        ),
    )
}

fn glass_marker(rect: Rectangle<i32, Physical>) -> OutputElement {
    OutputElement::new(
        Id::new(),
        Rectangle::new(rect.loc, (0, 0).into()),
        Draw::Solid([0.0; 4]),
    )
}

fn render_region_rgba(
    renderer: &mut Renderer,
    name: &'static str,
    whole: Rectangle<i32, Physical>,
    region: Rectangle<i32, Physical>,
    elements: Vec<OutputElement>,
) -> Vec<u8> {
    let target = renderer::texture(renderer, name, (whole.size.w, whole.size.h)).unwrap();
    scene::draw_into(
        renderer,
        &target,
        elements,
        whole.size,
        Transform::Normal,
        [0.0, 0.0, 0.0, 1.0],
    )
    .unwrap();
    renderer
        .read(
            &target,
            meridian_vulkan::Region {
                x: region.loc.x.cast_unsigned(),
                y: region.loc.y.cast_unsigned(),
                width: region.size.w.cast_unsigned(),
                height: region.size.h.cast_unsigned(),
            },
        )
        .and_then(|rb| rb.rgba())
        .unwrap()
}

fn behind_window_found(
    index: usize,
    behind: usize,
    sidebar_rect: Rectangle<i32, Physical>,
    scale: f64,
) -> Found {
    Found {
        index,
        behind,
        skip_below: 0,
        behind_end: None,
        behind_window: true,
        glass: Glass {
            shapes: Vec::new(),
            contrast: Contrast::None,
            frost: 4,
            bends: true,
        },
        placed: vec![Placed {
            rect: sidebar_rect.to_f64(),
            radii: [0.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale,
            at_edge: [true; 4],
        }],
        room: None,
        within: Some(sidebar_rect),
        clip: None,
        app: true,
        content_stamp: None,
        stretched: false,
        resizing: false,
        surface_alpha: 1.0,
        min_backdrop: None,
    }
}
