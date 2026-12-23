use std::os::unix::fs::PermissionsExt as _;

use super::*;

#[test]
fn a_file_kept_is_the_user_s_alone_in_folders_of_theirs() {
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("state/meridian/window-sizes");
    let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
    for contents in ["first", "second"] {
        Job::Save {
            file: file.clone(),
            contents: contents.into(),
            what: "window sizes",
        }
        .run();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), contents);
        assert_eq!(mode(&file), 0o600);
    }
    assert_eq!(mode(&root.path().join("state")), 0o700);
    assert_eq!(mode(&root.path().join("state/meridian")), 0o700);
}
