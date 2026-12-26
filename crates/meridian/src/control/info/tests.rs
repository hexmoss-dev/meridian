use std::os::unix::fs::{PermissionsExt as _, symlink};

use super::Image;

#[test]
fn write_png_replaces_symlink_without_overwriting_target() {
    let dir = tempfile::tempdir().expect("tempdir");
    let victim = dir.path().join("victim.txt");
    std::fs::write(&victim, b"keep-me").expect("write victim");
    let shot = dir.path().join("shot.png");
    symlink(&victim, &shot).expect("symlink");

    let image = Image {
        width: 2,
        height: 2,
        pixels: vec![0xff; 16],
    };
    image.write_png(&shot).expect("write png");

    assert_eq!(
        std::fs::read(&victim).expect("read victim"),
        b"keep-me",
        "symlink target must remain untouched"
    );
    let meta = shot.symlink_metadata().expect("shot metadata");
    assert!(
        !meta.file_type().is_symlink(),
        "shot path should be replaced with a regular file"
    );
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let bytes = std::fs::read(&shot).expect("read png");
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
}
