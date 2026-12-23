use super::*;

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!(
        "meridian-accent-icons-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("a folder");
    folder
}

#[test]
fn the_copies_base_comes_first_and_only_once() {
    let base = Path::new("/run/user/1000/meridian");
    assert_eq!(
        with_base(base, Some("/opt/share:/run/user/1000/meridian:/usr/share")),
        "/run/user/1000/meridian:/opt/share:/usr/share"
    );
    assert_eq!(
        with_base(base, None),
        "/run/user/1000/meridian:/usr/local/share:/usr/share"
    );
    assert_eq!(
        without_base(base, "/run/user/1000/meridian:/opt/share:/usr/share"),
        "/opt/share:/usr/share"
    );
}

#[test]
fn an_icon_is_copied_with_its_accent_parts_in_the_accent() {
    let icon = r##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect class="accent" fill="#3584e4" width="64" height="64"/></svg>"##;
    let copied = recoloured(icon, 0xe62d42).expect("an SVG");
    assert!(copied.starts_with(r#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><style>"#));
    let tone = meridian_accent::icon_tones(0xe62d42).base;
    assert!(
        copied.contains(&format!(".accent {{ fill: #{tone:06x} !important; }}")),
        "{copied}"
    );
    assert!(
        copied.ends_with(r##"<rect class="accent" fill="#3584e4" width="64" height="64"/></svg>"##)
    );
    assert!(recoloured("not an icon", 0).is_none());
}

#[test]
fn only_icons_with_accent_parts_are_copied_and_stale_copies_go() {
    let installed = folder("installed");
    let places = installed.join("scalable/places");
    fs::create_dir_all(&places).expect("the places");
    fs::write(
        places.join("folder.svg"),
        r##"<svg><path class="accent" fill="#3584e4" d="M0 0h1v1z"/></svg>"##,
    )
    .expect("a folder icon");
    let scaled = installed.join("16x16@2/places");
    fs::create_dir_all(&scaled).expect("the scaled places");
    std::os::unix::fs::symlink(
        "../../scalable/places/folder.svg",
        scaled.join("folder.svg"),
    )
    .expect("a scaled symlink");
    fs::write(
        places.join("user-trash.svg"),
        r#"<svg><path d="M0 0h1v1z"/></svg>"#,
    )
    .expect("a trash icon");
    let base = folder("base");
    let stale = base.join("icons/Meridian/scalable/places/gone.svg");
    fs::create_dir_all(stale.parent().expect("its folder")).expect("the copies' folder");
    fs::write(&stale, "<svg/>").expect("a stale copy");

    assert_eq!(
        copy(&base, std::slice::from_ref(&installed), 0x2190a4).expect("copied"),
        2
    );
    let copied = base.join("icons/Meridian/scalable/places");
    let folder_icon = fs::read_to_string(copied.join("folder.svg")).expect("the copy");
    let tone = meridian_accent::icon_tones(0x2190a4).base;
    assert!(
        folder_icon.contains(&format!("#{tone:06x}")),
        "{folder_icon}"
    );
    let scaled_icon = fs::read_to_string(base.join("icons/Meridian/16x16@2/places/folder.svg"))
        .expect("the scaled copy");
    assert!(
        scaled_icon.contains(&format!("#{tone:06x}")),
        "{scaled_icon}"
    );
    assert!(
        !copied.join("user-trash.svg").exists(),
        "nothing in the accent"
    );
    assert!(!stale.exists(), "the stale copy gone");
    assert!(!copied.join("folder.svg.new").exists());

    fs::remove_dir_all(&installed).expect("the installed theme removed");
    fs::remove_dir_all(&base).expect("the copies removed");
}
