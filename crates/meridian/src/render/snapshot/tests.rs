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
