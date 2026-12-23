use super::*;
use crate::{
    outputs::{Mode, PhysicalProperties, Subpixel},
    settings::{Shading, Wallpaper},
    workspaces::SCRATCHPAD,
};

#[test]
fn workspace_thumbnail_scales_whole_wallpaper_to_target_size() {
    let mut renderer = renderer::open_test_software();
    let output = Output::new(
        "TEST-THUMB".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (800, 400).into(),
        refresh: 60_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    output.change_current_state(Some(mode), Some(Transform::Normal), Some(1.0), None);

    let mut shell = Shell::default();
    shell.outputs.push(output.clone());
    shell.wallpaper.look = Wallpaper {
        primary: [0.0, 0.0, 0.0, 1.0],
        secondary: [1.0, 0.0, 0.0, 1.0],
        shading: Shading::Vertical,
        ..Wallpaper::default()
    };

    let thumb_size: Size<i32, Physical> = (80, 40).into();
    let target = renderer::texture(&mut renderer, "thumbnail", (80, 40)).expect("target");
    let assets = Assets::default();
    workspace(
        &mut renderer,
        &assets,
        &mut shell,
        &output,
        SCRATCHPAD,
        &[],
        &target,
    )
    .expect("record workspace thumbnail");
    renderer.flush().expect("flush thumbnail");

    let image = renderer::read(&mut renderer, &target, Rectangle::from_size(thumb_size))
        .expect("read thumbnail pixels");
    let pixel = |x: usize, y: usize| {
        let at = (y * 80 + x) * 4;
        &image.pixels[at..at + 4]
    };
    let top = pixel(40, 2);
    let bottom = pixel(40, 38);
    assert!(
        top[0] < 40,
        "top of vertical black->red thumbnail should stay dark, got {top:?}"
    );
    assert!(
        bottom[0] > 200,
        "bottom of vertical black->red thumbnail should show red bottom of wallpaper, got {bottom:?}"
    );
}

#[test]
fn workspace_thumbnail_paints_at_native_output_scale_and_downscales_on_rotated_output() {
    let mut renderer = renderer::open_test_software();
    let output = Output::new(
        "TEST-ROTATED-THUMB".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    // Portrait hardware panel rotated 270° to upright 1600x800 physical @ 2.0x.
    let mode = Mode {
        size: (800, 1600).into(),
        refresh: 60_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    output.change_current_state(Some(mode), Some(Transform::_270), Some(2.0), None);

    let mut shell = Shell::default();
    shell.outputs.push(output.clone());
    shell.wallpaper.look = Wallpaper {
        primary: [0.0, 0.0, 0.0, 1.0],
        secondary: [0.0, 0.0, 1.0, 1.0],
        shading: Shading::Vertical,
        ..Wallpaper::default()
    };

    let thumb_size: Size<i32, Physical> = (160, 80).into();
    let assets = Assets::default();
    let (elements, drawn_size) =
        workspace_elements(&mut renderer, &assets, &mut shell, &output, SCRATCHPAD, &[]);
    assert_eq!(
        drawn_size,
        Size::from((1600, 800)),
        "workspace thumbnail must paint in upright native output coordinates to reuse window caches"
    );
    assert_eq!(
        elements[0].geometry,
        Rectangle::from_size(Size::from((1600, 800)))
    );

    let target = renderer::texture(&mut renderer, "rot-thumb", (160, 80)).expect("target");
    workspace(
        &mut renderer,
        &assets,
        &mut shell,
        &output,
        SCRATCHPAD,
        &[],
        &target,
    )
    .expect("record rotated workspace thumbnail");
    renderer.flush().expect("flush rotated thumbnail");

    let image = renderer::read(&mut renderer, &target, Rectangle::from_size(thumb_size))
        .expect("read rotated thumbnail pixels");
    let pixel = |x: usize, y: usize| {
        let at = (y * 160 + x) * 4;
        &image.pixels[at..at + 4]
    };
    assert!(
        pixel(80, 2)[2] < 40,
        "top should stay dark: {:?}",
        pixel(80, 2)
    );
    assert!(
        pixel(80, 77)[2] > 200,
        "bottom should show blue bottom of wallpaper: {:?}",
        pixel(80, 77)
    );
}

#[test]
fn punch_out_backdrops_carves_floor_under_sidebar_while_keeping_foreground_and_corners() {
    let win_rect = Rectangle::<f64, Physical>::new((20.0, 20.0).into(), (480.0, 280.0).into());
    let hole = Rectangle::<i32, Physical>::new((20, 20).into(), (240, 280).into());
    let inner_holes: Vec<_> = straight_interior_rects(win_rect, [16.0; 4], false)
        .into_iter()
        .filter_map(|strip| strip.intersection(hole))
        .collect();
    let collected = vec![CollectedPane {
        marker: 1,
        content_floor: 3,
        hole,
        inner_holes,
        pane: BackdropPane {
            rect: Rectangle::new((0.0, 0.0).into(), (240.0, 280.0).into()),
            radii: [0.0; 4],
            opacity: 1.0,
            contrast: Contrast::None,
            frost: 4,
        },
        clip: Some((
            Rectangle::new((0.0, 0.0).into(), (480.0, 280.0).into()),
            [16.0; 4],
        )),
    }];

    let fg_id = Id::new();
    let marker_id = Id::new();
    let floor_id = Id::new();
    let content_floor_id = Id::new();
    let corner_border_id = Id::new();

    let mut floor = Element::new(
        floor_id,
        Rectangle::new((20, 20).into(), (480, 280).into()),
        Draw::Solid([0.1, 0.1, 0.1, 1.0]),
    );
    floor.opaque = vec![floor.geometry];

    let elements = vec![
        Element::new(fg_id, hole, Draw::Solid([0.1, 0.1, 0.1, 0.25])),
        Element::new(
            marker_id,
            Rectangle::new((20, 20).into(), (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        floor,
        Element::new(
            content_floor_id,
            Rectangle::new((20, 20).into(), (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        Element::new(
            corner_border_id,
            Rectangle::new((18, 18).into(), (20, 20).into()),
            Draw::Solid([0.0, 0.0, 0.0, 0.5]),
        ),
    ];

    let punched = punch_out_backdrops(elements, &collected);
    let fg = punched.iter().find(|el| el.id == fg_id).expect("fg kept");
    assert_eq!(fg.area(), Some(hole));
    assert!(punched.iter().any(|el| el.id == marker_id));
    assert!(punched.iter().any(|el| el.id == content_floor_id));

    let floor_pieces: Vec<_> = punched
        .iter()
        .filter(|el| el.id == floor_id)
        .filter_map(Element::area)
        .collect();
    assert_eq!(
        floor_pieces,
        vec![Rectangle::new((260, 20).into(), (240, 280).into())],
        "floor under behind_window sidebar must be removed while keeping right page intact"
    );
    let floor_el = punched.iter().find(|el| el.id == floor_id).unwrap();
    assert_eq!(
        floor_el.opaque,
        vec![Rectangle::new((260, 20).into(), (240, 280).into())]
    );

    let corner = punched
        .iter()
        .find(|el| el.id == corner_border_id)
        .expect("curved corner border/shadow must not be clipped out");
    assert_eq!(
        corner.area(),
        Some(Rectangle::new((18, 18).into(), (20, 20).into()))
    );
}
