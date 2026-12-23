use super::*;

const SOURCES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/cursors");

fn word(file: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(file[at..at + 4].try_into().unwrap())
}

fn sources(theme: &Theme) -> BTreeMap<String, String> {
    fs::read_dir(SOURCES)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "svg"))
        .map(|path| {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let source = recoloured(&fs::read_to_string(&path).unwrap(), &name, theme);
            (name, source)
        })
        .collect()
}

#[test]
fn an_xcursor_file_says_where_each_image_is() {
    let image = |size: u32, value: u8| Image {
        size,
        hotspot: [1, 2],
        delay: 60,
        pixels: vec![value; (size * size * 4) as usize],
    };
    let file = xcursor(&[image(2, 7), image(3, 9)]);
    assert_eq!(&file[..4], b"Xcur");
    assert_eq!([word(&file, 4), word(&file, 12)], [16, 2]);
    for (entry, (size, value)) in [(2, 7), (3, 9)].into_iter().enumerate() {
        let toc = 16 + entry * 12;
        assert_eq!([word(&file, toc), word(&file, toc + 4)], [IMAGE, size]);
        let at = word(&file, toc + 8) as usize;
        let header: Vec<u32> = (0..9).map(|index| word(&file, at + index * 4)).collect();
        assert_eq!(header, [36, IMAGE, size, 1, size, size, 1, 2, 60]);
        assert_eq!(file[at + 36], value);
    }
    assert_eq!(file.len(), 16 + 2 * 12 + 2 * 36 + (4 + 9) * 4);
}

#[test]
fn a_swapped_cursor_trades_ink_and_edge_before_taking_the_theme_s_ink() {
    let classic = &THEMES[2];
    let source = r##"<path fill="#fff" stroke="#1b1c20"/>"##;
    assert_eq!(
        recoloured(source, "pointer", classic),
        r##"<path fill="#000" stroke="#fff"/>"##
    );
    assert_eq!(
        recoloured(source, "default", classic),
        r##"<path fill="#fff" stroke="#000"/>"##
    );
    assert_eq!(
        recoloured(source, "copy", &THEMES[3]),
        r##"<path fill="#fff" stroke="#1fa64a"/>"##
    );
}

#[test]
fn a_badge_cursor_draws_the_arrow_it_shows_from_another_file() {
    let theme = &THEMES[0];
    let sources = sources(theme);
    let copy = drawn("copy", &sources["copy"], 24, &sources).unwrap();
    // Inside the arrow's body, drawn only through default.svg; the
    // shadow's filter rounds the ink a little.
    let at = (10 * 24 + 7) * 4;
    let ink = [0x20, 0x1c, 0x1b, 0xff];
    assert!(
        copy[at..at + 4]
            .iter()
            .zip(ink)
            .all(|(&channel, wanted)| channel.abs_diff(wanted) <= 4),
        "{:?}",
        &copy[at..at + 4]
    );
}

#[test]
fn a_hotspot_is_the_pixel_holding_the_point_at_every_size() {
    assert_eq!(held([5.6, 3.1], 24), [5, 3]);
    assert_eq!(held([5.6, 3.1], 96), [22, 12]);
    assert_eq!(held([12.5, 12.5], 36), [18, 18]);
    assert_eq!(held([24.0, -1.0], 24), [23, 0]);
}

#[test]
fn an_animated_cursor_turns_its_part_an_equal_step_each_frame() {
    let source = r#"<g transform="rotate(0 12 12)"/>"#;
    let turned = frames("wait", source, 4).unwrap();
    assert_eq!(turned[1], r#"<g transform="rotate(90 12 12)"/>"#);
    assert_eq!(turned.len(), 4);
    assert!(matches!(
        frames("wait", "<g/>", 4),
        Err(Error::NoSpin(_, 4))
    ));
}

#[test]
fn every_cursor_of_the_table_is_built_in_every_theme_with_its_other_names() {
    let out = std::env::temp_dir().join(format!("meridian-cursor-theme-{}", std::process::id()));
    build(Path::new(SOURCES), &out).unwrap();
    let table: BTreeMap<String, Cursor> =
        toml::from_str(&fs::read_to_string(Path::new(SOURCES).join("cursors.toml")).unwrap())
            .unwrap();
    assert_eq!(
        sources(&THEMES[0]).keys().collect::<Vec<_>>(),
        table.keys().collect::<Vec<_>>()
    );
    for theme in &THEMES {
        let folder = out.join(theme.name);
        assert_eq!(
            folder.join("index.theme").exists(),
            theme.comment.is_some(),
            "{}",
            theme.name
        );
        for (name, cursor) in &table {
            let file = fs::read(folder.join("cursors").join(name)).unwrap();
            let images = SIZES.len() as u32 * cursor.frames;
            assert_eq!(word(&file, 12), images, "{} {name}", theme.name);
            for alias in &cursor.aliases {
                let link = fs::read_link(folder.join("cursors").join(alias)).unwrap();
                assert_eq!(link, Path::new(name));
            }
        }
    }
    fs::remove_dir_all(out).unwrap();
}
