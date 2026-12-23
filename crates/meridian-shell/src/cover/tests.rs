use super::*;

fn make_picture(width: u32, height: u32, rgba: [u8; 4]) -> meridian_picture::Picture {
    meridian_picture::Picture {
        width,
        height,
        pixels: rgba.repeat((width * height) as usize),
        drawing: false,
    }
}

#[test]
fn scale_of_handles_rotated_hidpi_tablet_output() {
    let mut portrait_panel = Output::new("DSI-1", 1440, 900);
    portrait_panel.transform = Transform::_90;
    portrait_panel.mode = Some((1800, 2880));
    assert!((scale_of(&[portrait_panel]) - 2.0).abs() < 0.01);

    let mut desktop = Output::new("DP-1", 2560, 1440);
    desktop.mode = Some((2560, 1440));
    assert!((scale_of(&[desktop]) - 1.0).abs() < 0.01);
    assert!((scale_of(&[]) - 1.0).abs() < 0.01);
}

#[test]
fn hidpi_target_pixels_scales_cleanly_for_card_and_pill() {
    assert_eq!(target_pixels(280.0, 1.0), 280);
    assert_eq!(target_pixels(280.0, 2.0), 560);
    assert_eq!(target_pixels(48.0, 2.0), 96);
    assert_eq!(target_pixels(280.0, 3.0), 840);
}

#[test]
fn aspect_framing_distinguishes_album_art_from_wide_video_thumbnails() {
    assert!(!is_framed_aspect(560, 560));
    assert!(!is_framed_aspect(480, 360));
    assert!(is_framed_aspect(1280, 720));
    assert!(is_framed_aspect(320, 180));
    assert!(is_framed_aspect(720, 1280));
}

#[test]
fn loaded_cover_keeps_hidpi_card_and_downscales_small_variant_without_upscaling() {
    let wide = make_picture(1280, 720, [200, 60, 40, 255]);
    let loaded = build_loaded_cover(wide, 560, 96).expect("wide cover built");
    assert!(loaded.framed);
    assert_eq!((loaded.card.width, loaded.card.height), (560, 315));
    let small = loaded.small.expect("small pill bitmap generated");
    assert_eq!(small.height, 96);
    assert!(small.width >= 170);

    // Small source art must never be upscaled on CPU.
    let tiny = make_picture(32, 32, [10, 200, 20, 255]);
    let tiny_loaded = build_loaded_cover(tiny, 560, 96).expect("tiny cover built");
    assert!(!tiny_loaded.framed);
    assert_eq!((tiny_loaded.card.width, tiny_loaded.card.height), (32, 32));
    assert!(tiny_loaded.small.is_none());
}
