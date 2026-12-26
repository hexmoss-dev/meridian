use std::path::Path;

use super::*;

fn write(directory: &Path, name: &str, text: &str) {
    fs::create_dir_all(directory).unwrap();
    fs::write(directory.join(name), text).unwrap();
}

#[test]
fn desktops_are_found_by_name_the_first_directory_winning() {
    let root = tempfile::tempdir().unwrap();
    let (local, system) = (root.path().join("local"), root.path().join("system"));
    write(
        &system,
        "meridian.desktop",
        "[Desktop Entry]\nName=Meridian\nExec=meridian --session\nDesktopNames=meridian;\n",
    );
    write(
        &local,
        "meridian.desktop",
        "[Desktop Entry]\nName=Meridian (local)\nExec=/opt/meridian --session\n",
    );
    write(
        &system,
        "another.desktop",
        "[Desktop Entry]\nName=another\nExec=another\n[Desktop Action x]\nName=Not this\n",
    );
    write(
        &system,
        "notes.txt",
        "[Desktop Entry]\nName=Not one\nExec=x\n",
    );
    let found = find(&[local, system], |_| true);
    assert_eq!(
        found,
        [
            Desktop {
                id: "another".to_owned(),
                name: "another".to_owned(),
                exec: "another".to_owned(),
                desktop_names: None,
            },
            Desktop {
                id: "meridian".to_owned(),
                name: "Meridian (local)".to_owned(),
                exec: "/opt/meridian --session".to_owned(),
                desktop_names: None,
            },
        ]
    );
}

#[test]
fn hidden_desktops_and_those_not_installed_are_left_out() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("wayland-sessions");
    write(
        &directory,
        "gone.desktop",
        "[Desktop Entry]\nName=Gone\nExec=gone\nHidden=true\n",
    );
    write(
        &directory,
        "missing.desktop",
        "[Desktop Entry]\nName=Missing\nExec=missing\nTryExec=missing\n",
    );
    write(
        &directory,
        "broken.desktop",
        "[Desktop Entry]\nName=Broken\n",
    );
    write(
        &directory,
        "here.desktop",
        "[Desktop Entry]\nName=Here\nExec=here\nTryExec=here\n",
    );
    let found = find(&[directory], |program| program == "here");
    let ids: Vec<&str> = found.iter().map(|desktop| desktop.id.as_str()).collect();
    assert_eq!(ids, ["here"]);
}

#[test]
fn oversized_desktop_entry_is_skipped() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("wayland-sessions");
    let mut content = String::from("[Desktop Entry]\nName=Big\nExec=big\n#");
    content.extend(std::iter::repeat_n('a', 64 * 1024));
    write(&directory, "big.desktop", &content);
    assert_eq!(find(&[directory], |_| true), Vec::<Desktop>::new());
}

#[test]
fn fifo_desktop_entry_is_skipped_without_blocking() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("wayland-sessions");
    fs::create_dir_all(&directory).unwrap();
    let fifo = directory.join("hung.desktop");
    let dir_clone = directory.clone();
    let found = crate::desktops_picked::tests::run_against_fifo(&fifo, move |_| {
        find(&[dir_clone], |_| true)
    })
    .expect("scanning a FIFO .desktop entry must not block");
    assert_eq!(found, Vec::<Desktop>::new());
}
