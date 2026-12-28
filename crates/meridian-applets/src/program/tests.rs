use super::*;

fn folder_with(manifest: &str) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("a folder");
    std::fs::write(folder.path().join(MANIFEST), manifest).expect("the manifest");
    folder
}

#[test]
fn a_manifest_names_its_applet_and_program() {
    let folder = folder_with(
        "[Applet]\nId=someone/weather\nName=Weather\nIcon=weather-clear-symbolic\n\
         Exec=run.sh\nPlaces=panel;dock;\n",
    );
    let manifest = Manifest::read(folder.path()).expect("a manifest");
    assert_eq!(manifest.id, "someone/weather");
    assert_eq!(manifest.name, "Weather");
    assert_eq!(manifest.exec, folder.path().join("run.sh"));
    assert_eq!(manifest.places, [Place::Panel, Place::Dock]);
}

#[test]
fn an_id_is_an_author_and_a_name() {
    for id in [
        "weather",
        "someone/",
        "a/b/c",
        "someone/weather#2",
        "some one/x",
    ] {
        let folder = folder_with(&format!("[Applet]\nId={id}\nName=X\nExec=run\n"));
        assert!(Manifest::read(folder.path()).is_err(), "{id}");
    }
}

#[test]
fn a_program_out_of_the_applet_s_folder_is_refused() {
    let folder = folder_with("[Applet]\nId=someone/x\nName=X\nExec=run\n");
    std::fs::write(folder.path().join("run"), "#!/bin/sh\n").expect("the program");
    assert!(Manifest::read(folder.path()).is_ok());
    for exec in ["/bin/true", "../run", "./../run"] {
        std::fs::write(
            folder.path().join(MANIFEST),
            format!("[Applet]\nId=someone/x\nName=X\nExec={exec}\n"),
        )
        .expect("the manifest");
        assert!(Manifest::read(folder.path()).is_err(), "{exec}");
    }
    std::os::unix::fs::symlink("/bin/true", folder.path().join("linked")).expect("a link");
    std::fs::write(
        folder.path().join(MANIFEST),
        "[Applet]\nId=someone/x\nName=X\nExec=linked\n",
    )
    .expect("the manifest");
    assert!(matches!(
        Manifest::read(folder.path()),
        Err(ManifestError::Outside { .. })
    ));
}

#[test]
fn an_icon_shipped_in_the_folder_is_found_there() {
    let folder = folder_with("");
    let icon = |icon: &str| {
        std::fs::write(
            folder.path().join(MANIFEST),
            format!("[Applet]\nId=someone/x\nName=X\nIcon={icon}\nExec=run\n"),
        )
        .expect("the manifest");
        Manifest::read(folder.path()).expect("a manifest").icon
    };
    std::fs::create_dir(folder.path().join("icons")).expect("a folder of icons");
    for picture in ["x.svg", "icons/x.png"] {
        std::fs::write(folder.path().join(picture), "").expect("the icon");
        let found = folder.path().join(picture);
        assert_eq!(icon(picture), found.to_string_lossy());
    }
    assert_eq!(icon("weather-clear-symbolic"), "weather-clear-symbolic");
    assert_eq!(icon("/usr/share/x.svg"), "/usr/share/x.svg");
    for elsewhere in ["../x.svg", "icons/none.svg"] {
        assert_eq!(icon(elsewhere), "application-x-executable-symbolic");
    }
}

#[test]
fn empty_exec_is_refused_and_empty_icon_uses_fallback() {
    let folder = folder_with("[Applet]\nId=someone/x\nName=X\nExec=\n");
    assert!(
        matches!(
            Manifest::read(folder.path()),
            Err(ManifestError::Outside { .. })
        ),
        "empty Exec= must be rejected instead of resolving to the applet folder"
    );

    for blank in ["", "   "] {
        std::fs::write(
            folder.path().join(MANIFEST),
            format!("[Applet]\nId=someone/x\nName=X\nIcon={blank}\nExec=run\n"),
        )
        .expect("the manifest");
        let manifest = Manifest::read(folder.path()).expect("valid manifest");
        assert_eq!(
            manifest.icon, "application-x-executable-symbolic",
            "blank Icon={blank:?} must fall back to default icon"
        );
    }
}

#[test]
fn a_manifest_for_a_later_protocol_is_refused() {
    let manifest = |protocol: &str| {
        let folder = folder_with(&format!(
            "[Applet]\nId=someone/x\nName=X\nExec=run\n{protocol}"
        ));
        Manifest::read(folder.path()).map(|manifest| manifest.protocol)
    };
    assert_eq!(manifest("").ok(), Some(1));
    assert_eq!(
        manifest(&format!("Protocol={PROTOCOL}\n")).ok(),
        Some(PROTOCOL)
    );
    for later in [
        format!("Protocol={}\n", PROTOCOL + 1),
        "Protocol=two\n".to_owned(),
    ] {
        assert!(
            matches!(manifest(&later), Err(ManifestError::Protocol { .. })),
            "{later}"
        );
    }
}

#[test]
fn a_manifest_that_cannot_be_read_is_told_with_why_and_a_folder_without_one_is_not() {
    let source = tempfile::tempdir().expect("a source");
    for (name, manifest) in [
        (
            "good",
            Some("[Applet]\nId=someone/good\nName=Good\nExec=run\n"),
        ),
        ("broken", Some("[Applet]\nId=someone/broken\nName=Broken\n")),
        ("other", None),
    ] {
        let folder = source.path().join(name);
        std::fs::create_dir(&folder).expect("a folder");
        if let Some(manifest) = manifest {
            std::fs::write(folder.join(MANIFEST), manifest).expect("the manifest");
        }
    }
    let (found, unread) = scan_all(source.path());
    let found: Vec<&str> = found.iter().map(|manifest| manifest.id.as_str()).collect();
    assert_eq!(found, ["someone/good"]);
    assert_eq!(unread.len(), 1);
    assert_eq!(unread[0].0, source.path().join("broken"));
    assert!(matches!(
        unread[0].1,
        ManifestError::Missing { key: "Exec", .. }
    ));
}

#[test]
fn an_odd_setting_in_one_applet_leaves_the_others_found() {
    let source = tempfile::tempdir().expect("a source");
    for (name, setting) in [
        ("good", ""),
        ("odd", "[Setting every]\nType=number\nMin=10\nMax=5\n"),
    ] {
        let folder = source.path().join(name);
        std::fs::create_dir(&folder).expect("an applet folder");
        std::fs::write(
            folder.join(MANIFEST),
            format!("[Applet]\nId=someone/{name}\nName={name}\nExec=run\n{setting}"),
        )
        .expect("the manifest");
    }
    let found: Vec<String> = scan(source.path())
        .into_iter()
        .map(|manifest| manifest.id)
        .collect();
    assert_eq!(found, ["someone/good", "someone/odd"]);
}

#[test]
fn duplicate_setting_keys_are_deduplicated_in_manifest() {
    let folder = folder_with(
        "[Applet]\nId=someone/dup\nName=Dup\nExec=run\n\
         [Setting units]\nType=text\nDefault=first\n\
         [Setting units]\nType=text\nDefault=second\n\
         [Setting units ]\nType=text\nDefault=third\n",
    );
    let manifest = Manifest::read(folder.path()).expect("manifest");
    assert_eq!(manifest.settings.len(), 1);
    assert_eq!(manifest.settings[0].key, "units");
    assert_eq!(
        manifest.settings[0].default,
        crate::settings::AppletValue::Text("second".to_owned())
    );
}
