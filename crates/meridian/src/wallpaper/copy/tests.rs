use super::*;

fn picture(width: i32, height: i32, value: u8) -> Picture {
    Picture::new(width, height, vec![value; (width * height * 4) as usize])
}

fn source(folder: &Path, name: &str, bytes: &[u8]) -> Source {
    let path = folder.join(name);
    fs::write(&path, bytes).expect("the picture written");
    Source::of(&path).expect("the picture's file")
}

#[test]
fn a_copy_is_read_back_for_the_same_file_and_size_only() {
    let folder = tempfile::tempdir().expect("a folder");
    let copies = folder.path().join("copies");
    let source = source(folder.path(), "day.jxl", b"a picture");
    assert!(
        read(&copies, &source, Some((4, 2))).is_none(),
        "none made yet"
    );
    write(&copies, &source, Some((4, 2)), &picture(4, 3, 7)).expect("written");
    let copy = read(&copies, &source, Some((4, 2))).expect("read back");
    assert_eq!((copy.width, copy.height), (4, 3));
    copy.with_pixels(|pixels| assert_eq!(pixels, vec![7; 48]));
    assert!(kept(&copies, &source, Some((4, 2))));
    assert!(
        read(&copies, &source, Some((8, 4))).is_none(),
        "made for another size"
    );
    assert!(read(&copies, &source, None).is_none(), "made scaled");
    assert!(!kept(&copies, &source, None));
}

#[test]
fn a_copy_of_a_file_changed_since_is_not_read() {
    let folder = tempfile::tempdir().expect("a folder");
    let copies = folder.path().join("copies");
    let before = source(folder.path(), "day.jxl", b"a picture");
    write(&copies, &before, None, &picture(2, 2, 1)).expect("written");
    let after = source(folder.path(), "day.jxl", b"another picture");
    assert!(read(&copies, &after, None).is_none());
    assert!(!kept(&copies, &after, None));
}

#[test]
fn a_copy_cut_short_is_not_read() {
    let folder = tempfile::tempdir().expect("a folder");
    let copies = folder.path().join("copies");
    let source = source(folder.path(), "day.jxl", b"a picture");
    write(&copies, &source, None, &picture(2, 2, 1)).expect("written");
    let copy = copy_path(&copies, &source.path);
    let bytes = fs::read(&copy).expect("the copy");
    fs::write(&copy, &bytes[..bytes.len() - 1]).expect("cut short");
    assert!(read(&copies, &source, None).is_none());
    assert!(!kept(&copies, &source, None));
    fs::write(&copy, b"meridian-wallp1\n").expect("all but the magic cut");
    assert!(read(&copies, &source, None).is_none());
}

#[test]
fn copies_of_pictures_not_set_are_deleted() {
    let folder = tempfile::tempdir().expect("a folder");
    let copies = folder.path().join("copies");
    let day = source(folder.path(), "day.jxl", b"day");
    let night = source(folder.path(), "night.jxl", b"night");
    write(&copies, &day, None, &picture(1, 1, 1)).expect("written");
    write(&copies, &night, None, &picture(1, 1, 2)).expect("written");
    let ended = copies.join(".0123.rgba.4194305-0");
    let writing = copies.join(format!(".0123.rgba.{}-7", std::process::id()));
    fs::write(&ended, b"half").expect("a partial copy");
    fs::write(&writing, b"half").expect("a partial copy");
    prune(&copies, std::slice::from_ref(&night.path));
    assert!(read(&copies, &day, None).is_none());
    assert!(read(&copies, &night, None).is_some());
    assert!(!ended.exists(), "left by a writer that ended");
    assert!(writing.exists(), "still being written here");
    assert_eq!(fs::read_dir(&copies).expect("the copies").count(), 2);
}
