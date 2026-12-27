use super::*;

#[test]
fn a_list_gives_its_pairs_and_single_pictures() {
    let folder = std::env::temp_dir().join(format!("wallpapers-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    for name in ["day.png", "night.png", "plain.png"] {
        std::fs::write(folder.join(name), "").unwrap();
    }
    let at = |name: &str| folder.join(name).display().to_string();
    let text = format!(
        r#"<?xml version="1.0"?>
<!DOCTYPE wallpapers SYSTEM "gnome-wp-list.dtd">
<wallpapers>
  <wallpaper deleted="false">
<name xml:lang="de">Tag</name>
<name>Day &amp; Night</name>
<filename>{day}</filename>
<filename-dark>{night}</filename-dark>
<options>zoom</options>
  </wallpaper>
  <wallpaper>
<name>Plain</name>
<filename>{plain}</filename>
  </wallpaper>
  <wallpaper deleted="true">
<name>Gone</name>
<filename>{plain}</filename>
  </wallpaper>
  <wallpaper>
<name>Missing</name>
<filename>{missing}</filename>
  </wallpaper>
  <wallpaper>
<name>Slideshow</name>
<filename>{slides}</filename>
  </wallpaper>
</wallpapers>"#,
        day = at("day.png"),
        night = at("night.png"),
        plain = at("plain.png"),
        missing = at("missing.png"),
        slides = at("slides.xml"),
    );
    let uri = |name: &str| meridian_desktop::exec::uri_of_path(&folder.join(name));
    let listed = parse(&text);
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(
        listed,
        [
            Wallpaper {
                name: "Day & Night".to_owned(),
                light: uri("day.png"),
                dark: uri("night.png"),
                added: false,
            },
            Wallpaper {
                name: "Plain".to_owned(),
                light: uri("plain.png"),
                dark: uri("plain.png"),
                added: false,
            },
        ]
    );
}

#[test]
fn read_wallpaper_bytes_rejects_special_oversized_and_non_image_files() {
    let dir = tempfile::tempdir().unwrap();

    let dev_zero = read_wallpaper_bytes(Path::new("/dev/zero"), 1024).unwrap_err();
    assert_eq!(dev_zero.kind(), io::ErrorKind::InvalidInput);

    let fifo = dir.path().join("pipe.png");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .unwrap();
    let fifo_err = read_wallpaper_bytes(&fifo, 1024).unwrap_err();
    assert_eq!(fifo_err.kind(), io::ErrorKind::InvalidInput);

    let text = dir.path().join("secret.txt");
    std::fs::write(&text, b"not an image").unwrap();
    let text_err = read_wallpaper_bytes(&text, 1024).unwrap_err();
    assert_eq!(text_err.kind(), io::ErrorKind::InvalidData);

    let oversized = dir.path().join("big.png");
    let mut big_png = b"\x89PNG\r\n\x1a\n".to_vec();
    big_png.resize(2048, 0);
    std::fs::write(&oversized, &big_png).unwrap();
    let size_err = read_wallpaper_bytes(&oversized, 1024).unwrap_err();
    assert_eq!(size_err.kind(), io::ErrorKind::InvalidInput);

    let valid = dir.path().join("ok.png");
    std::fs::write(&valid, b"\x89PNG\r\n\x1a\nrest").unwrap();
    assert_eq!(read_wallpaper_bytes(&valid, 1024).unwrap().len(), 12);
}

#[test]
fn installed_skips_fifo_xml_lists_without_blocking() {
    let dir = tempfile::tempdir().unwrap();
    let lists = dir.path().join(LISTS);
    std::fs::create_dir_all(&lists).unwrap();
    let fifo = lists.join("hang.xml");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .unwrap();
    assert_eq!(installed_in(&[dir.path().to_path_buf()]), Vec::new());
}

#[test]
fn write_unique_copy_avoids_overwriting_existing_files_and_sets_0600() {
    use std::os::unix::fs::MetadataExt as _;

    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("backgrounds");
    let source = Path::new("photo.png");
    let first = write_unique_copy(&folder, source, b"one").unwrap();
    let second = write_unique_copy(&folder, source, b"two").unwrap();
    assert_eq!(first, folder.join("photo.png"));
    assert_eq!(second, folder.join("photo-2.png"));
    assert_eq!(std::fs::read(&first).unwrap(), b"one");
    assert_eq!(std::fs::read(&second).unwrap(), b"two");
    assert_eq!(std::fs::metadata(&first).unwrap().mode() & 0o777, 0o600);
}
