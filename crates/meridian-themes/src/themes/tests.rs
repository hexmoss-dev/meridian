use std::fs;

use super::*;

#[test]
fn each_style_takes_its_own_variant_of_a_theme_that_has_both() {
    let installed = |name: &str| matches!(name, "paper" | "paper-dark" | "Ink" | "Ink-Dark");
    assert_eq!(
        variant("paper", true, installed).as_deref(),
        Some("paper-dark")
    );
    assert_eq!(
        variant("paper-dark", false, installed).as_deref(),
        Some("paper")
    );
    assert_eq!(variant("Ink", true, installed).as_deref(), Some("Ink-Dark"));
    assert_eq!(variant("paper-dark", true, installed), None, "already dark");
    assert_eq!(variant("paper", false, installed), None, "already light");
    assert_eq!(variant("plain", true, installed), None, "no dark variant");
    assert_eq!(
        variant("lone-dark", false, installed),
        None,
        "no light variant"
    );
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("meridian-themes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, path: &str, content: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn folder(&self, path: &str) {
        fs::create_dir_all(self.0.join(path)).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ids(themes: &[Theme]) -> Vec<&str> {
    themes.iter().map(|theme| theme.id.as_str()).collect()
}

#[test]
fn icon_themes_list_icons_and_are_named_by_their_index() {
    let user = Scratch::new("icons-user");
    let system = Scratch::new("icons-system");
    system.file(
        "papirus/index.theme",
        "[Icon Theme]\nName=Papirus\nDirectories=16x16/apps\n",
    );
    system.file(
        "arrows/index.theme",
        "[Icon Theme]\nName=Arrows\nInherits=Adwaita\n",
    );
    system.folder("arrows/cursors");
    system.file(
        "secret/index.theme",
        "[Icon Theme]\nName=Secret\nDirectories=a\nHidden=true\n",
    );
    system.file(
        "hicolor/index.theme",
        "[Icon Theme]\nName=Hicolor\nDirectories=a\n",
    );
    user.file(
        "papirus/index.theme",
        "[Icon Theme]\nName=My Papirus\nDirectories=16x16/apps\n",
    );
    user.file(
        "aqua/index.theme",
        "[Icon Theme]\nName=aqua\nDirectories=a\n",
    );
    system.file(
        "Adwaita/index.theme",
        "[Icon Theme]\nName=Adwaita\nDirectories=a\nHidden=true\n",
    );
    let themes = icon_themes(&[user.0.clone(), system.0.clone()]);
    assert_eq!(ids(&themes), ["Adwaita", "aqua", "papirus"]);
    assert_eq!(themes[2].name, "My Papirus");
}

#[test]
fn a_folder_of_icons_without_an_index_leaves_the_theme_of_its_name_listed() {
    let copies = Scratch::new("icons-copies");
    let system = Scratch::new("icons-installed");
    copies.file("Meridian/scalable/places/folder.svg", "<svg/>");
    system.file(
        "Meridian/index.theme",
        "[Icon Theme]\nName=Meridian\nDirectories=scalable/places\n",
    );
    system.file(
        "Hidden/index.theme",
        "[Icon Theme]\nName=Hidden\nDirectories=a\n",
    );
    copies.file(
        "Hidden/index.theme",
        "[Icon Theme]\nName=Hidden\nDirectories=a\nHidden=true\n",
    );
    let themes = icon_themes(&[copies.0.clone(), system.0.clone()]);
    assert_eq!(ids(&themes), ["Meridian"]);
}

#[test]
fn cursor_themes_have_cursors() {
    let system = Scratch::new("cursors");
    let user = Scratch::new("cursors-user");
    system.folder("arrows/cursors");
    system.folder("default/cursors");
    system.file("papirus/index.theme", "[Icon Theme]\nDirectories=a\n");
    user.file("arrows/index.theme", "[Icon Theme]\nName=Arrows\n");
    assert_eq!(
        ids(&cursor_themes(&[user.0.clone(), system.0.clone()])),
        ["arrows"]
    );
}

#[test]
fn sound_themes_are_those_whose_index_says_so() {
    let system = Scratch::new("sounds");
    system.file(
        "meridian/index.theme",
        "[Sound Theme]\nName=Meridian\nInherits=freedesktop\n",
    );
    system.file(
        "secret/index.theme",
        "[Sound Theme]\nName=Secret\nHidden=true\n",
    );
    system.file("icons/index.theme", "[Icon Theme]\nName=Icons\n");
    system.folder("bare/stereo");
    let themes = sound_themes(std::slice::from_ref(&system.0));
    assert_eq!(ids(&themes), ["meridian"]);
    assert_eq!(themes[0].name, "Meridian");
}

#[test]
fn gtk_themes_have_a_gtk_3_folder_and_the_built_in_one() {
    let system = Scratch::new("gtk");
    system.file("Breeze/gtk-3.0/gtk.css", "");
    system.file("Old/gtk-2.0/gtkrc", "");
    system.folder("Adwaita/gtk-3.0");
    assert_eq!(
        ids(&gtk_themes(std::slice::from_ref(&system.0))),
        ["Adwaita", "Breeze"]
    );
}
