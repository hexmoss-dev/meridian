use std::fs;

use super::*;

fn applet(manifest: &str, program: Option<u32>) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("a folder");
    fs::write(folder.path().join(MANIFEST), manifest).expect("the manifest");
    if let Some(mode) = program {
        let run = folder.path().join("run");
        fs::write(&run, "#!/bin/sh\n").expect("the program");
        fs::set_permissions(&run, fs::Permissions::from_mode(mode)).expect("its mode");
    }
    folder
}

fn told(folder: &Path) -> Vec<String> {
    let shown = folder.display().to_string();
    check(folder)
        .iter()
        .map(|fault| fault.to_string().replace(&shown, "FOLDER"))
        .collect()
}

const FINE: &str = "[Applet]\nId=someone/fine\nName=Fine\nExec=run\n";

#[test]
fn an_applet_that_works_as_its_manifest_says_has_nothing_wrong() {
    let folder = applet(
        &format!("{FINE}Places=panel;dock;\n[Setting city]\nType=text\nDefault=Kyiv\n"),
        Some(0o755),
    );
    assert_eq!(told(folder.path()), Vec::<String>::new());
}

#[test]
fn a_manifest_that_cannot_be_read_is_all_that_is_told() {
    let folder = applet("[Applet]\nId=fine\nName=Fine\nExec=run\n", None);
    assert_eq!(
        told(folder.path()),
        ["FOLDER/applet.ini: the id \"fine\" is not author/name"]
    );
}

#[test]
fn a_program_that_cannot_run_is_told() {
    let folder = applet(FINE, None);
    assert_eq!(
        told(folder.path()),
        ["FOLDER/run: there is no such program"]
    );
    let folder = applet(FINE, Some(0o644));
    assert_eq!(told(folder.path()), ["FOLDER/run: not executable"]);
    let folder = applet(FINE, None);
    fs::create_dir(folder.path().join("run")).expect("a folder in its place");
    assert_eq!(
        told(folder.path()),
        ["FOLDER/run: not a file the shell can run"]
    );
}

#[test]
fn what_the_shell_passes_over_is_told() {
    let folder = applet(
        &format!(
            "{FINE}Places=panel;desk;\nIcon=pictures/sun.svg\n\
             [Setting units]\nType=choice\nChoices=metric;imperial;\nDefault=kelvin\n"
        ),
        Some(0o755),
    );
    assert_eq!(
        told(folder.path()),
        [
            "FOLDER/applet.ini: Places names \"desk\", neither panel nor dock",
            "FOLDER/applet.ini: the icon \"pictures/sun.svg\" is no picture in the applet's \
             folder",
            "FOLDER/applet.ini: [Setting units]: its Default \"kelvin\" is not one it takes",
        ]
    );
    fs::create_dir(folder.path().join("pictures")).expect("its pictures");
    fs::write(folder.path().join("pictures/sun.svg"), "<svg/>").expect("its icon");
    assert_eq!(told(folder.path()).len(), 2, "the icon found");
}
