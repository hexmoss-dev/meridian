use std::{
    cell::Cell,
    io,
    path::{Path, PathBuf},
};

use super::*;

const BLUE: [u8; 4] = [0x35, 0x84, 0xe4, 0xff];
const RED: [u8; 4] = [0xe0, 0x30, 0x30, 0xff];

fn solid_picture(rgba: [u8; 4]) -> Picture {
    let side = SAMPLE as u32;
    Picture {
        width: side,
        height: side,
        pixels: rgba.into_iter().cycle().take(SAMPLE * SAMPLE * 4).collect(),
        drawing: false,
    }
}

fn expected_hex(rgba: [u8; 4], dark: bool) -> String {
    let rgb = [rgba[0], rgba[1], rgba[2]];
    let pixels = vec![rgb; SAMPLE * SAMPLE];
    meridian_accent::from_pixels(&pixels, SAMPLE, dark)
        .map(meridian_accent::hex)
        .expect("chromatic test picture yields an accent")
}

fn saved_accent() -> WallpaperAccent {
    WallpaperAccent {
        light: "#112233".to_owned(),
        dark: "#445566".to_owned(),
    }
}

#[test]
fn same_uri_load_error_preserves_existing_wallpaper_accent() {
    let calls = Cell::new(0_usize);
    let uri = "file:///missing-wallpaper.png";
    let update = async_io::block_on(take_update(uri, uri, |_path: &Path| {
        calls.set(calls.get() + 1);
        async { Err(LoadError::File(io::Error::from(io::ErrorKind::NotFound))) }
    }))
    .expect("update computed");

    assert_eq!(calls.get(), 1);
    let mut kept = saved_accent();
    assert!(!update.apply(&mut kept));
    assert_eq!(kept, saved_accent());
}

#[test]
fn split_uris_update_light_and_preserve_failed_dark() {
    let blue_path = PathBuf::from("/wallpapers/blue.png");
    let update = async_io::block_on(take_update(
        "file:///wallpapers/blue.png",
        "file:///wallpapers/missing-dark.png",
        |path: &Path| {
            let match_blue = path == blue_path;
            async move {
                if match_blue {
                    Ok(solid_picture(BLUE))
                } else {
                    Err(LoadError::File(io::Error::from(io::ErrorKind::NotFound)))
                }
            }
        },
    ))
    .expect("update computed");

    let mut kept = saved_accent();
    assert!(update.apply(&mut kept));
    assert_eq!(kept.light, expected_hex(BLUE, false));
    assert_eq!(kept.dark, "#445566");
}

#[test]
fn split_uris_preserve_failed_light_and_update_dark() {
    let red_path = PathBuf::from("/wallpapers/red.png");
    let update = async_io::block_on(take_update(
        "file:///wallpapers/missing-light.png",
        "file:///wallpapers/red.png",
        |path: &Path| {
            let match_red = path == red_path;
            async move {
                if match_red {
                    Ok(solid_picture(RED))
                } else {
                    Err(LoadError::Refused("corrupt image".to_owned()))
                }
            }
        },
    ))
    .expect("update computed");

    let mut kept = saved_accent();
    assert!(update.apply(&mut kept));
    assert_eq!(kept.light, "#112233");
    assert_eq!(kept.dark, expected_hex(RED, true));
}

#[test]
fn split_uris_both_failing_preserve_existing_wallpaper_accent() {
    let update = async_io::block_on(take_update(
        "file:///wallpapers/missing-light.png",
        "file:///wallpapers/missing-dark.png",
        |_path: &Path| async { Err(LoadError::NotFile) },
    ))
    .expect("update computed");

    let mut kept = saved_accent();
    assert!(!update.apply(&mut kept));
    assert_eq!(kept, saved_accent());
}

#[test]
fn invalid_non_empty_uri_preserves_existing_wallpaper_accent() {
    let calls = Cell::new(0_usize);
    let uri = "https://example.com/wallpaper.png";
    let update = async_io::block_on(take_update(uri, uri, |_path: &Path| {
        calls.set(calls.get() + 1);
        async { Err(LoadError::NotFile) }
    }))
    .expect("update computed");

    assert_eq!(calls.get(), 0);
    let mut kept = saved_accent();
    assert!(!update.apply(&mut kept));
    assert_eq!(kept, saved_accent());
}

#[test]
fn empty_uri_clears_accent_to_empty() {
    let calls = Cell::new(0_usize);
    let clear_both = async_io::block_on(take_update("", "", |_path: &Path| {
        calls.set(calls.get() + 1);
        async { Err(LoadError::NotFile) }
    }))
    .expect("clear-both update computed");

    assert_eq!(calls.get(), 0);
    let mut kept = saved_accent();
    assert!(clear_both.apply(&mut kept));
    assert_eq!(kept, WallpaperAccent::default());

    let clear_light_keep_dark = async_io::block_on(take_update(
        "",
        "file:///wallpapers/missing-dark.png",
        |_path: &Path| async { Err(LoadError::NotFile) },
    ))
    .expect("clear-light update computed");

    let mut kept = saved_accent();
    assert!(clear_light_keep_dark.apply(&mut kept));
    assert_eq!(kept.light, "");
    assert_eq!(kept.dark, "#445566");
}

#[test]
fn same_uri_successful_decode_updates_both_accents_with_single_load() {
    let calls = Cell::new(0_usize);
    let update = async_io::block_on(take_update(
        "file:///wallpapers/blue.png",
        "file:///wallpapers/blue.png",
        |_path: &Path| {
            calls.set(calls.get() + 1);
            async { Ok(solid_picture(BLUE)) }
        },
    ))
    .expect("same-uri update computed");

    assert_eq!(calls.get(), 1);
    let mut kept = WallpaperAccent::default();
    assert!(update.apply(&mut kept));
    assert_eq!(kept.light, expected_hex(BLUE, false));
    assert_eq!(kept.dark, expected_hex(BLUE, true));
    assert!(!update.apply(&mut kept));
}

#[test]
fn split_uris_successful_decode_updates_each_side() {
    let blue_path = PathBuf::from("/wallpapers/blue.png");
    let red_path = PathBuf::from("/wallpapers/red.png");
    let calls = Cell::new(0_usize);
    let update = async_io::block_on(take_update(
        "file:///wallpapers/blue.png",
        "file:///wallpapers/red.png",
        |path: &Path| {
            calls.set(calls.get() + 1);
            let chosen = if path == blue_path {
                BLUE
            } else {
                assert_eq!(path, red_path);
                RED
            };
            async move { Ok(solid_picture(chosen)) }
        },
    ))
    .expect("split-uris update computed");

    assert_eq!(calls.get(), 2);
    let mut kept = WallpaperAccent::default();
    assert!(update.apply(&mut kept));
    assert_eq!(kept.light, expected_hex(BLUE, false));
    assert_eq!(kept.dark, expected_hex(RED, true));
}
