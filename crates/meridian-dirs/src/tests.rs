use std::os::unix::ffi::OsStringExt;

use super::*;

fn environment(set: &[(&str, OsString)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let set: Vec<(String, OsString)> = set
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect();
    move |name| {
        set.iter()
            .find(|(set, _)| set == name)
            .map(|(_, value)| value.clone())
    }
}

#[test]
fn a_relative_folder_is_passed_over_for_the_default() {
    let folders = data_folders_in(environment(&[
        ("HOME", "/home/someone".into()),
        ("XDG_DATA_HOME", "data".into()),
        ("XDG_DATA_DIRS", "share:/opt/share::/usr/share".into()),
    ]));
    assert_eq!(
        folders,
        [
            PathBuf::from("/home/someone/.local/share"),
            PathBuf::from("/opt/share"),
            PathBuf::from("/usr/share"),
        ]
    );
}

#[test]
fn a_list_of_nothing_absolute_is_the_default() {
    let folders = data_folders_in(environment(&[
        ("HOME", "/home/someone".into()),
        ("XDG_DATA_DIRS", "share:".into()),
    ]));
    assert_eq!(
        folders,
        [
            PathBuf::from("/home/someone/.local/share"),
            PathBuf::from("/usr/local/share"),
            PathBuf::from("/usr/share"),
        ]
    );
}

#[test]
fn without_a_home_the_user_s_folders_are_under_the_root() {
    let folders = data_folders_in(environment(&[("XDG_DATA_DIRS", "/usr/share".into())]));
    assert_eq!(
        folders,
        [PathBuf::from("/.local/share"), PathBuf::from("/usr/share")]
    );
}

#[test]
fn a_folder_named_in_bytes_not_utf_8_is_kept_as_it_is() {
    let named = OsString::from_vec(b"/usr/sh\xffre".to_vec());
    let folders = data_folders_in(environment(&[
        ("HOME", "/home/someone".into()),
        ("XDG_DATA_HOME", named.clone()),
        (
            "XDG_DATA_DIRS",
            OsString::from_vec(b"/opt/\xfe:/usr/share".to_vec()),
        ),
    ]));
    assert_eq!(
        folders,
        [
            PathBuf::from(named),
            PathBuf::from(OsString::from_vec(b"/opt/\xfe".to_vec())),
            PathBuf::from("/usr/share"),
        ]
    );
}

#[test]
fn a_runtime_directory_unset_or_relative_is_none() {
    assert_eq!(runtime_dir_in(&environment(&[])), None);
    let relative = environment(&[("XDG_RUNTIME_DIR", "run/user".into())]);
    assert_eq!(runtime_dir_in(&relative), None);
    let set = environment(&[("XDG_RUNTIME_DIR", "/run/user/1000".into())]);
    assert_eq!(runtime_dir_in(&set), Some(PathBuf::from("/run/user/1000")));
}

#[test]
fn a_folder_listed_twice_is_searched_once() {
    let folders = data_folders_in(environment(&[
        ("HOME", "/home/someone".into()),
        ("XDG_DATA_HOME", "/usr/share".into()),
        ("XDG_DATA_DIRS", "/usr/share:/usr/share".into()),
    ]));
    assert_eq!(folders, [PathBuf::from("/usr/share")]);
}
