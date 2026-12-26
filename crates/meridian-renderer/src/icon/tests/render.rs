use super::super::*;
use super::{at_one, svg};

#[test]
fn an_icon_is_looked_for_at_its_size_on_the_layout() {
    assert_eq!(Drawing::square(32, 2.0).size(), 16);
    assert_eq!(Drawing::square(48, 2.0).size(), 24);
    assert_eq!(Drawing::square(32, 1.0).size(), 32);
    assert_eq!(icon_pixels(Size::new(24.0, 24.0), 1.5).size(), 16);
    assert_eq!(icon_pixels(Size::new(36.0, 36.0), 1.5).size(), 24);
    assert_eq!(icon_pixels(Size::new(48.0, 48.0), 1.5).size(), 32);
    assert_eq!(icon_pixels(Size::new(36.0, 36.0), 1.5).scale, 2);
}

fn pixels(picture: Picture) -> Vec<u8> {
    let painted = match picture {
        Picture::Pixels(pixmap) => return pixmap.data().to_vec(),
        Picture::Painted(painted) => painted,
    };
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let size = painted.bounds.size;
    let target =
        crate::gpu::texture(&mut gpu.renderer, "test", (size.w, size.h)).expect("a texture");
    let job = Job {
        painted: &painted,
        target: &target,
        at: Point::from((0, 0)),
    };
    color_glyphs::draw(&mut gpu.renderer, &mut Rasterizer::default(), &[job]).expect("drawn");
    crate::gpu::testing::read(&mut gpu.renderer, &target, painted.bounds)
        .expect("read back")
        .pixels
}

#[test]
fn each_part_of_a_symbolic_icon_is_drawn_in_its_own_colour() {
    let file = svg(concat!(
        r##"<style>rect { fill: #ffffff }</style>"##,
        r##"<rect x="0" y="0" width="4" height="8" fill="#123456"/>"##,
        r##"<path d="M4 0h4v8h-4z" style="fill:#2e3436"/>"##,
        r##"<path class="error" d="M8 0h4v8h-4z" fill="#123456"/>"##,
        r##"<path class="success" d="M12 0h4v8h-4z" fill="#123456" opacity="0.5"/>"##,
        r##"<path d="M0 12h16" fill="none" stroke="#2e3436" stroke-width="2"/>"##,
        r##"<path d="M0 14h8v2h-8z" fill="none" stroke="none"/>"##,
    ));
    let pixels = pixels(drawn(&file, (16, 16), true, 0).expect("drawn").0);
    std::fs::remove_file(&file).expect("the icon removed");
    let pixel = |x: u32, y: u32| {
        let at = (y * 16 + x) as usize * 4;
        <[u8; 4]>::try_from(&pixels[at..at + 4]).expect("a pixel")
    };
    assert_eq!(pixel(2, 4), [0, 0, 0, 255], "foreground, over its styles");
    assert_eq!(
        pixel(6, 4),
        [0, 0, 0, 255],
        "foreground, over its own style"
    );
    assert_eq!(pixel(10, 4), [0, 0, 255, 255], "error");
    assert_eq!(pixel(14, 4), [128, 0, 0, 128], "half success");
    assert_eq!(pixel(4, 12), [0, 0, 0, 255], "a stroke in the foreground");
    assert_eq!(pixel(4, 15), [0; 4], "nothing where nothing is painted");
}

fn workspace_icons(relative: &str) -> Option<std::path::PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    if path.is_dir() {
        return Some(path);
    }
    assert!(
        !Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml")).is_file(),
        "missing workspace icon directory at {}",
        path.display()
    );
    None
}

#[test]
fn meridians_symbolic_icons_cover_in_one_colour_what_they_cover_drawn_as_they_are() {
    fn symbolic(directory: &Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(directory).expect("a directory of icons") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                symbolic(&path, found);
            } else if path.to_string_lossy().ends_with("-symbolic.svg") {
                found.push(path);
            }
        }
    }
    let Some(icons) = workspace_icons("../../data/icons") else {
        return;
    };
    let mut files = Vec::new();
    symbolic(&icons, &mut files);
    assert!(files.len() > 150, "{} icons", files.len());
    for file in files {
        let data = std::fs::read(&file).expect("an icon");
        let coverage = |style_sheet: Option<String>| {
            let options = usvg::Options {
                style_sheet,
                ..usvg::Options::default()
            };
            let tree = usvg::Tree::from_data(&data, &options).expect("an icon read");
            let mut pixmap = Pixmap::new(32, 32).expect("pixels");
            resvg::render(&tree, Transform::from_scale(2.0, 2.0), &mut pixmap.as_mut());
            pixmap
                .pixels()
                .iter()
                .map(|pixel| pixel.alpha())
                .collect::<Vec<u8>>()
        };
        let (own, coloured) = (coverage(None), coverage(Some(SYMBOLIC.to_owned())));
        let apart = own
            .iter()
            .zip(&coloured)
            .filter(|(own, coloured)| own.abs_diff(**coloured) > 8)
            .count();
        assert_eq!(apart, 0, "{}", file.display());
    }
}

#[test]
fn meridians_full_colour_icons_are_all_painted_on_the_gpu() {
    fn full_colour(directory: &Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(directory).expect("a directory of icons") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                full_colour(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "svg")
                && !path.to_string_lossy().ends_with("-symbolic.svg")
            {
                found.push(path);
            }
        }
    }
    let Some(theme) = workspace_icons("../../data/icons/Meridian") else {
        return;
    };
    let mut files = Vec::new();
    full_colour(&theme, &mut files);
    assert!(files.len() > 300, "{} icons", files.len());
    let options = usvg::Options {
        style_sheet: Some(accent_sheet(0xe62d42)),
        ..usvg::Options::default()
    };
    for file in files {
        let data = std::fs::read(&file).expect("an icon");
        let tree = usvg::Tree::from_data(&data, &options).expect("an icon read");
        assert!(
            svg::painted(&tree, (64, 64)).is_ok(),
            "{} is left to resvg",
            file.display()
        );
    }
}

#[test]
fn a_full_colour_icon_keeps_its_colours_and_reads_no_other_file() {
    let outside = svg(r##"<rect width="16" height="16" fill="#00ff00"/>"##);
    let file = svg(&format!(
        r##"<rect width="16" height="8" fill="#ff0000"/><image y="8" width="16" height="8" href="{}"/>"##,
        outside.display()
    ));
    let pixels = pixels(drawn(&file, (32, 32), false, 0).expect("drawn").0);
    std::fs::remove_file(&file).expect("the icon removed");
    std::fs::remove_file(&outside).expect("the other removed");
    assert_eq!(&pixels[..4], [255, 0, 0, 255]);
    let below = (24 * 32 + 16) * 4;
    assert_eq!(&pixels[below..below + 4], [0, 0, 0, 0]);
}

#[test]
fn a_full_colour_icons_accent_parts_are_drawn_in_the_accent() {
    let file = svg(concat!(
        r##"<rect class="accent" width="8" height="8" fill="#3584e4"/>"##,
        r##"<rect class="accent-deep" x="8" width="8" height="8" fill="#3584e4"/>"##,
        r##"<rect y="8" width="16" height="8" fill="#ff0000"/>"##,
    ));
    let (picture, accented) = drawn(&file, (16, 16), false, 0x00ff00).expect("drawn");
    let colours = pixels(picture);
    assert!(accented);
    let tones = meridian_accent::icon_tones(0x00ff00);
    let rgba = |tone: u32| [(tone >> 16) as u8, (tone >> 8) as u8, tone as u8, 255];
    assert_eq!(&colours[..4], rgba(tones.base), "the front in the accent");
    assert_eq!(
        &colours[12 * 4..13 * 4],
        rgba(tones.deep),
        "the back a step deeper"
    );
    let below = (12 * 16 + 8) * 4;
    assert_eq!(
        &colours[below..below + 4],
        [255, 0, 0, 255],
        "its own colour"
    );
    let plain = svg(r##"<rect width="16" height="16" fill="#3584e4"/>"##);
    let (picture, accented) = drawn(&plain, (16, 16), false, 0x00ff00).expect("drawn");
    assert!(!accented);
    assert_eq!(
        &pixels(picture)[..4],
        [0x35, 0x84, 0xe4, 255],
        "as the file has it"
    );
    std::fs::remove_file(&file).expect("the icon removed");
    std::fs::remove_file(&plain).expect("the other removed");
}

#[test]
fn a_full_colour_icons_accent_gradient_stops_recolour() {
    let file = svg(concat!(
        r##"<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1">"##,
        r##"<stop offset="0%" class="accent-deep-stop" stop-color="#3584e4"/>"##,
        r##"<stop offset="100%" class="accent-deep-stop" stop-color="#3584e4"/>"##,
        r##"</linearGradient></defs><rect width="16" height="16" fill="url(#g)"/>"##,
    ));
    let (picture, accented) = drawn(&file, (16, 16), false, 0x00ff00).expect("drawn");
    let colours = pixels(picture);
    std::fs::remove_file(&file).expect("the icon removed");
    assert!(accented);
    let deep = meridian_accent::icon_tones(0x00ff00).deep;
    let expected = [(deep >> 16) as u8, (deep >> 8) as u8, deep as u8, 255];
    assert_eq!(&colours[..4], expected, "gradient stop follows accent-deep");
}

#[test]
fn a_widget_icon_is_drawn_for_meridian_without_any_theme() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let icons = Icons::default();
    icons.prepare("no-such-theme");
    let name = "go-next-symbolic";
    assert!(!icons.want("no-such-theme", &[name.to_owned()], at_one((16, 16))));
    assert_eq!(
        icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
        (1, 1)
    );
    assert!(!icons.0.borrow().drawing, "no thread looked in a theme");
    let icon = icons.icon(&[name], at_one((16, 16))).expect("the icon");
    assert!(icon.symbolic);
    let pixels = crate::gpu::testing::read(
        &mut gpu.renderer,
        &icon.texture,
        crate::geometry::Rectangle::from_size((16, 16).into()),
    )
    .expect("read back")
    .pixels;
    let pixel = |x: usize, y: usize| {
        <[u8; 4]>::try_from(&pixels[(y * 16 + x) * 4..][..4]).expect("a pixel")
    };
    let [red, green, blue, alpha] = pixel(8, 5);
    assert_eq!([red, green, blue], [0; 3], "in the foreground");
    assert!(alpha > 160, "on the stroke: {alpha}");
    assert_eq!(pixel(2, 8), [0; 4], "beside it");
    assert_eq!(pixel(13, 8), [0; 4], "past its tip");
}

#[test]
fn a_fallback_widget_icon_is_not_drawn_before_asking_the_theme() {
    let icons = Icons::default();
    icons.prepare("no-such-theme");
    let names = [
        "custom-icon-symbolic".to_owned(),
        "go-next-symbolic".to_owned(),
    ];
    assert!(!icons.want("no-such-theme", &names, at_one((16, 16))));
    assert!(
        icons.0.borrow().drawing,
        "the earlier name is looked up in the theme first"
    );
}

#[test]
fn scaled_icon_pixels_uses_canonical_power_of_two_buckets() {
    let size = Size::from((112.0, 112.0));
    let output = Scale::from(1.75);
    let natural = icon_pixels(Size::from((112.0 * 1.75, 112.0 * 1.75)), 1.75);

    // Rest (0.57x), intermediate hover frames, peak (1.0x), and slight
    // spring overshoot all map to the exact canonical peak drawing.
    for scale in [0.5, 0.5714, 0.72, 0.89, 0.95, 1.0, 1.05, 1.25] {
        assert_eq!(
            scaled_icon_pixels(size, (scale, scale), output),
            natural,
            "scale={scale}"
        );
    }

    // Deeper downscales use power-of-two half buckets while keeping the
    // canonical optical logical size.
    let half = scaled_icon_pixels(size, (0.4, 0.4), output);
    assert_eq!(half.pixels, (98, 98));
    assert_eq!(half.logical, natural.logical);
    assert_eq!(scaled_icon_pixels(size, (0.25, 0.25), output), half);

    let quarter = scaled_icon_pixels(size, (0.2, 0.2), output);
    assert_eq!(quarter.pixels, (49, 49));
    assert_eq!(quarter.logical, natural.logical);

    // Larger static upscales quantize to 2x, 4x buckets.
    let double = scaled_icon_pixels(Size::from((32.0, 32.0)), (2.0, 2.0), Scale::from(1.0));
    assert_eq!(double.pixels, (64, 64));
    assert_eq!(double.logical, 64);
    assert_eq!(
        scaled_icon_pixels(Size::from((32.0, 32.0)), (1.5, 1.5), Scale::from(1.0)),
        double
    );
}

#[test]
fn resolve_file_rejects_oversized_and_fifo_icons() {
    use std::{os::unix::fs::OpenOptionsExt as _, sync::mpsc, time::Duration};

    let dir = tempfile::tempdir().unwrap();
    let oversized = dir.path().join("huge.svg");
    let mut svg_text =
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><!--"#
            .to_owned();
    svg_text.push_str(&"a".repeat(4 * 1024 * 1024 + 64));
    svg_text.push_str(r#"--><rect width="16" height="16" fill="black"/></svg>"#);
    std::fs::write(&oversized, svg_text).unwrap();
    assert!(
        worker::resolve_file(&oversized, false, at_one((16, 16)), 0, None).is_none(),
        "oversized icon file must be rejected"
    );

    let fifo = dir.path().join("pipe.svg");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let fifo_for_thread = fifo.clone();
    let handle = std::thread::spawn(move || {
        let resolved =
            worker::resolve_file(&fifo_for_thread, false, at_one((16, 16)), 0, None).is_some();
        let _ = tx.send(resolved);
    });
    let received = rx.recv_timeout(Duration::from_millis(300));
    if received.is_err() {
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(&fifo);
    }
    let _ = handle.join();
    assert!(
        !received.expect("resolve_file must not block on FIFO"),
        "FIFO icon file must be rejected"
    );
}

#[test]
fn oversized_png_icon_is_rejected_before_decoding() {
    let png_header = |width: u32, height: u32| {
        let mut bytes = Vec::with_capacity(24);
        bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes
    };

    for (width, height) in [(16384, 16384), (4097, 16), (16, 4097), (0, 16)] {
        let header = png_header(width, height);
        let err = raster::drawn_bytes(Path::new("bomb.png"), &header, (32, 32), false, 0).err();
        assert!(
            matches!(err, Some(raster::DrawError::TooLarge(w, h)) if (w, h) == (width, height)),
            "expected TooLarge({width}, {height}), got {err:?}"
        );
    }

    let valid_png = Pixmap::new(4, 4)
        .expect("a pixmap")
        .encode_png()
        .expect("encoded png");
    assert!(raster::drawn_bytes(Path::new("ok.png"), &valid_png, (16, 16), false, 0).is_ok());
}
