use super::*;

#[test]
fn a_picture_is_decoded_upright_and_premultiplied() {
    // A PNG of two pixels across, red then half-covered blue, turned a
    // quarter by its EXIF orientation: upright, it is one across and
    // two down.
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path().join("turned.png");
    write_turned_png(&path);
    let uri = meridian_desktop::exec::uri_of_path(&path);
    let picture = Picture::load(None, &uri, None).expect("decoded");
    assert_eq!((picture.width, picture.height), (1, 2));
    picture.with_pixels(|pixels| {
        assert_eq!(pixels.len(), 8);
        // Turned clockwise, what was on the left is on top.
        assert_eq!(pixels[..4], [0xFF, 0, 0, 0xFF]);
        assert_eq!(pixels[4..], [0, 0, 0x80, 0x80]);
    });
}

#[test]
fn a_picture_is_kept_scaled_to_cover_and_read_from_its_copy() {
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path().join("wide.png");
    let file = std::fs::File::create(&path).expect("the file");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 40, 10);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&[0, 128, 255, 255].repeat(400)))
        .expect("the picture written");
    let uri = meridian_desktop::exec::uri_of_path(&path);
    let copies = directory.path().join("copies");
    let picture = Picture::load(Some(&copies), &uri, Some((8, 4))).expect("decoded");
    assert_eq!((picture.width, picture.height), (16, 4));
    let source = copy::Source::of(&path).expect("the file");
    assert!(copy::kept(&copies, &source, Some((8, 4))));
    let read = Picture::load(Some(&copies), &uri, Some((8, 4))).expect("read");
    assert_eq!((read.width, read.height), (16, 4));
    read.with_pixels(|pixels| assert_eq!(pixels[..4], [0, 128, 255, 255]));
    Picture::make_ready(&copies, &uri, None).expect("made whole");
    assert!(
        copy::kept(&copies, &source, None),
        "made for being kept whole"
    );
}

#[test]
fn a_picture_covers_the_largest_of_the_displays_on_each_side() {
    let display = |width, height, x| -> Display {
        (
            Size::from((width, height)),
            Rectangle::new((x, 0).into(), (width / 2, height / 2).into()),
        )
    };
    let displays = [display(2880, 1800, 0), display(1080, 1920, 1440)];
    let bounds = Rectangle::from_size((1980, 960).into());
    assert_eq!(
        cover(Placement::Zoomed, &displays, bounds),
        Some((2880, 1920))
    );
    assert_eq!(
        cover(Placement::Spanned, &displays, bounds),
        Some((3960, 1920)),
        "the whole layout at its sharpest"
    );
    assert_eq!(cover(Placement::Centered, &displays, bounds), None);
    assert_eq!(cover(Placement::Tiled, &displays, bounds), None);
    assert_eq!(cover(Placement::Zoomed, &[], bounds), None);
}

fn write_turned_png(path: &std::path::Path) {
    let file = std::fs::File::create(path).expect("the file");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 2, 1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("the header");
    // Little-endian TIFF with one entry: orientation (0x112) = 6.
    let exif: [u8; 26] = [
        b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
    ];
    writer
        .write_chunk(png::chunk::ChunkType(*b"eXIf"), &exif)
        .expect("the orientation");
    writer
        .write_image_data(&[0xFF, 0, 0, 0xFF, 0, 0, 0xFF, 0x80])
        .expect("the pixels");
}

#[test]
fn release_pixels_frees_backing_storage_and_preserves_identity() {
    let picture = Arc::new(Picture::new(4, 4, vec![0xAA; 64]));
    let kept = Arc::clone(&picture);
    assert!(picture.has_pixels());

    picture.release_pixels();
    assert!(!picture.has_pixels());
    assert!(Arc::ptr_eq(&picture, &kept));
    picture.with_pixels(|pixels| assert_eq!(pixels.len(), 0));
    assert_eq!(
        picture
            .pixels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .capacity(),
        0
    );
}
