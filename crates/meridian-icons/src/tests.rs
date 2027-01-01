use super::*;

const INDEX: &str = "# comment=ignored\n\
    [Icon Theme]\n\
    Name=Test\n\
    Inherits=Parent, Other\n\
    Directories=16x16/actions,scalable/actions,symbolic/ui\n\
    \n\
    [16x16/actions]\nSize=16\nType=Fixed\n\
    [scalable/actions]\nSize=48\nType=Scalable\nMinSize=8\nMaxSize=512\n\
    [symbolic/ui]\nSize=16\nScale=2\n";

#[test]
fn an_index_lists_its_directories_and_parents() {
    let (directories, inherits) = parse_index(INDEX);
    assert_eq!(inherits, ["Parent", "Other"]);
    assert_eq!(directories.len(), 3);
    assert_eq!(directories[0].kind, Kind::Fixed);
    assert_eq!((directories[1].min, directories[1].max), (8, 512));
    assert_eq!(
        (
            directories[2].kind,
            directories[2].scale,
            directories[2].threshold
        ),
        (Kind::Threshold, 2, 2)
    );
}

#[test]
fn sizes_match_by_the_kind_of_directory() {
    let (directories, _) = parse_index(INDEX);
    assert!(directories[0].matches(16, 1) && !directories[0].matches(17, 1));
    assert!(directories[1].matches(256, 1) && !directories[1].matches(16, 2));
    assert!(directories[2].matches(18, 2) && !directories[2].matches(19, 2));
    assert_eq!(directories[0].distance(24, 1), 8);
    assert_eq!(directories[1].distance(4, 1), 4);
}

#[test]
fn sizes_past_what_a_number_holds_are_far_from_any_asked_for() {
    let (directories, _) = parse_index(
        "[Icon Theme]\nDirectories=huge,wide\n\
         [huge]\nSize=2147483648\nScale=2\nType=Fixed\n\
         [wide]\nSize=4294967294\nThreshold=4\n",
    );
    assert!(directories[0].distance(16, 1) > 1 << 30);
    assert!(directories[1].matches(4_294_967_295, 1));
    assert!(directories[1].distance(16, 1) > 1 << 30);
}

#[test]
fn an_icon_is_found_in_the_theme_before_its_parents_and_then_unthemed() {
    let base = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = base.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "Child/index.theme",
        "[Icon Theme]\nInherits=Parent\nDirectories=a,missing\n\
         [a]\nSize=16\n[missing]\nSize=32\n",
    );
    write(
        "Parent/index.theme",
        "[Icon Theme]\nDirectories=b\n[b]\nSize=16\n",
    );
    write("Child/a/one.svg", "");
    write("Parent/b/one.svg", "");
    write("Parent/b/two.png", "");
    write("Child/a/legacy.xpm", "");
    write("Parent/b/legacy.png", "");
    write("pixmaps/four.svg", "");
    let theme = IconTheme::load_in(
        vec![base.path().to_owned(), base.path().join("pixmaps")],
        "Child",
    );
    // Non-existent subdirectories are pruned at load time.
    assert_eq!(theme.themes[0].directories.len(), 1);
    assert_eq!(
        theme.find("one", 16, 1),
        Some(base.path().join("Child/a/one.svg"))
    );
    assert_eq!(
        theme.find("two", 16, 1),
        Some(base.path().join("Parent/b/two.png"))
    );
    // .xpm is ignored so lookup falls through to the parent's .png.
    assert_eq!(
        theme.find("legacy", 16, 1),
        Some(base.path().join("Parent/b/legacy.png"))
    );
    assert_eq!(
        theme.find("four", 16, 1),
        Some(base.path().join("pixmaps/four.svg"))
    );
    assert_eq!(theme.find("three", 16, 1), None);
}

#[test]
fn watched_modification_times_invalidate_when_a_root_changes() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("Theme");
    std::fs::create_dir_all(root.join("a")).unwrap();
    std::fs::write(
        root.join("index.theme"),
        "[Icon Theme]\nDirectories=a\n[a]\nSize=16\n",
    )
    .unwrap();
    let theme = IconTheme::load_in(vec![base.path().to_owned()], "Theme");
    assert!(theme.watched_current());
    let later = SystemTime::now() + std::time::Duration::from_mins(1);
    std::fs::File::open(&root)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert!(!theme.watched_current());
}

#[test]
fn leaf_icon_folder_changes_invalidate_without_touching_theme_root() {
    let base = tempfile::tempdir().unwrap();
    let hicolor = base.path().join("hicolor");
    let apps = hicolor.join("scalable/apps");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        hicolor.join("index.theme"),
        "[Icon Theme]\nDirectories=scalable/apps,scalable/actions\n\
         [scalable/apps]\nSize=48\nType=Scalable\nMinSize=8\nMaxSize=512\n\
         [scalable/actions]\nSize=48\nType=Scalable\nMinSize=8\nMaxSize=512\n",
    )
    .unwrap();
    let hicolor_mtime = modified(&hicolor);
    let apps_mtime = modified(&apps);
    let theme = IconTheme::load_in(vec![base.path().to_owned()], "Meridian");
    assert_eq!(theme.find("demo", 48, 1), None);
    assert!(theme.watched_current());

    std::fs::write(apps.join("demo.svg"), "<svg/>").unwrap();
    if modified(&apps) == apps_mtime {
        let later = SystemTime::now() + std::time::Duration::from_secs(2);
        std::fs::File::open(&apps)
            .unwrap()
            .set_modified(later)
            .unwrap();
    }
    assert_eq!(
        modified(&hicolor),
        hicolor_mtime,
        "writing into scalable/apps leaves hicolor mtime unchanged"
    );
    assert!(
        !theme.watched_current(),
        "adding an svg to preexisting scalable/apps invalidates the theme"
    );
    let reloaded = IconTheme::load_in(vec![base.path().to_owned()], "Meridian");
    assert_eq!(reloaded.find("demo", 48, 1), Some(apps.join("demo.svg")));
}

#[test]
fn missing_spec_folder_watches_nearest_existing_ancestor() {
    let base = tempfile::tempdir().unwrap();
    let hicolor = base.path().join("hicolor");
    let scalable = hicolor.join("scalable");
    std::fs::create_dir_all(&scalable).unwrap();
    std::fs::write(
        hicolor.join("index.theme"),
        "[Icon Theme]\nDirectories=scalable/apps\n\
         [scalable/apps]\nSize=48\nType=Scalable\nMinSize=8\nMaxSize=512\n",
    )
    .unwrap();
    let hicolor_mtime = modified(&hicolor);
    let scalable_mtime = modified(&scalable);
    let theme = IconTheme::load_in(vec![base.path().to_owned()], "Meridian");
    assert!(theme.watched_current());

    let apps = scalable.join("apps");
    std::fs::create_dir(&apps).unwrap();
    if modified(&scalable) == scalable_mtime {
        let later = SystemTime::now() + std::time::Duration::from_secs(2);
        std::fs::File::open(&scalable)
            .unwrap()
            .set_modified(later)
            .unwrap();
    }
    assert_eq!(modified(&hicolor), hicolor_mtime);
    assert!(
        !theme.watched_current(),
        "creating scalable/apps under preexisting scalable invalidates the theme"
    );
}

#[test]
fn invalidate_cache_advances_revision_and_watched_paths_deduplicate() {
    let _guard = REVISION_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let base = tempfile::tempdir().unwrap();
    let hicolor = base.path().join("hicolor");
    std::fs::create_dir_all(hicolor.join("scalable/apps")).unwrap();
    std::fs::write(
        hicolor.join("index.theme"),
        "[Icon Theme]\nDirectories=scalable/apps,scalable/apps,../outside\n\
         [scalable/apps]\nSize=48\nType=Scalable\nMinSize=8\nMaxSize=512\n\
         [../outside]\nSize=48\n",
    )
    .unwrap();
    let before = IconTheme::revision();
    let theme = IconTheme::load_in(
        vec![base.path().to_owned(), base.path().to_owned()],
        "hicolor",
    );
    assert_eq!(theme.loaded_revision(), before);
    let watched: Vec<&Path> = theme.watched_paths().collect();
    let unique: HashSet<&Path> = watched.iter().copied().collect();
    assert_eq!(watched.len(), unique.len());
    assert!(unique.contains(hicolor.join("scalable/apps").as_path()));
    assert!(!unique.contains(base.path().join("outside").as_path()));

    IconTheme::invalidate_cache();
    assert!(IconTheme::revision() > before);
}

#[test]
fn of_several_names_the_first_the_theme_has_comes_before_its_parents() {
    let base = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = base.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "Child/index.theme",
        "[Icon Theme]\nInherits=Parent\nDirectories=a\n[a]\nSize=16\n",
    );
    write(
        "Parent/index.theme",
        "[Icon Theme]\nDirectories=b\n[b]\nSize=16\n",
    );
    for file in [
        "Child/a/generic.svg",
        "Child/a/generic-symbolic.svg",
        "Child/a/plain.svg",
        "Parent/b/specific.svg",
        "Parent/b/specific-symbolic.svg",
        "Parent/b/plain-symbolic.svg",
        "pixmaps/loose.png",
    ] {
        write(file, "");
    }
    let theme = IconTheme::load_in(
        vec![base.path().to_owned(), base.path().join("pixmaps")],
        "Child",
    );
    let first = |names: &[&str]| {
        theme
            .find_first(names, 16, 1)
            .map(|(name, file)| (name.to_owned(), file))
    };
    let at = |path: &str| base.path().join(path);
    assert_eq!(
        first(&["specific", "generic"]),
        Some(("generic".to_owned(), at("Child/a/generic.svg")))
    );
    assert_eq!(
        first(&["specific-symbolic", "generic-symbolic"]),
        Some((
            "generic-symbolic".to_owned(),
            at("Child/a/generic-symbolic.svg")
        ))
    );
    assert_eq!(
        first(&["specific-symbolic", "generic"]),
        Some((
            "specific-symbolic".to_owned(),
            at("Parent/b/specific-symbolic.svg")
        )),
        "a symbolic icon asked for first"
    );
    assert_eq!(
        first(&["specific", "generic-symbolic"]),
        Some(("specific".to_owned(), at("Parent/b/specific.svg"))),
        "a full-color icon in an inherited theme comes before a symbolic fallback"
    );
    assert_eq!(
        first(&["loose", "generic-symbolic"]),
        Some(("loose".to_owned(), at("pixmaps/loose.png"))),
        "a full-color icon in a base directory comes before a symbolic fallback"
    );
    assert_eq!(
        first(&["missing", "generic-symbolic"]),
        Some((
            "generic-symbolic".to_owned(),
            at("Child/a/generic-symbolic.svg")
        ))
    );
    assert_eq!(
        first(&["plain", "plain-symbolic"]),
        Some(("plain".to_owned(), at("Child/a/plain.svg")))
    );
    assert_eq!(
        first(&["none", "loose"]),
        Some(("loose".to_owned(), at("pixmaps/loose.png")))
    );
    assert_eq!(first(&["none", "neither"]), None);
}

fn workspace_icons() -> Option<PathBuf> {
    let icons = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/icons");
    if icons.is_dir() {
        return Some(icons);
    }
    assert!(
        !Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml")).is_file(),
        "missing workspace icon directory at {}",
        icons.display()
    );
    None
}

#[test]
fn meridians_theme_has_icons_for_file_types_devices_and_its_own_names() {
    let Some(icons) = workspace_icons() else {
        return;
    };
    let theme = IconTheme::load_in(vec![icons], "Meridian");
    // Names as a file's type gives them: its own, then a generic one.
    let shown = |names: &[&str], size| {
        let (_, file) = theme.find_first(names, size, 1).unwrap();
        let file = file.canonicalize().unwrap();
        file.file_stem().unwrap().to_string_lossy().into_owned()
    };
    assert_eq!(
        shown(&["text-x-csrc", "text-x-generic"], 64),
        "text-x-script"
    );
    assert_eq!(
        shown(&["text-rust-symbolic", "text-x-generic-symbolic"], 16),
        "text-x-script-symbolic"
    );
    assert_eq!(
        shown(&["application-pdf", "x-office-document"], 48),
        "application-pdf"
    );
    assert_eq!(
        shown(
            &["application-pdf-symbolic", "x-office-document-symbolic"],
            16
        ),
        "x-office-document-symbolic"
    );
    assert_eq!(
        shown(&["application-zip", "package-x-generic"], 32),
        "package-x-generic"
    );
    assert_eq!(
        shown(&["application-octet-stream", "application-x-generic"], 64),
        "application-x-generic"
    );
    // As a disk names a drive, and a device its microphone.
    assert_eq!(
        shown(&["drive-harddisk-solidstate", "drive-harddisk"], 48),
        "drive-harddisk"
    );
    assert_eq!(
        shown(&["audio-input-microphone-symbolic"], 16),
        "microphone-symbolic"
    );
    // Names Meridian's own parts give, as the widgets show them.
    for name in [
        "view-refresh-symbolic",
        "network-wireless-signal-good-symbolic",
        "preferences-system-privacy-symbolic",
        "accessories-calculator-symbolic",
        "emblem-ok-symbolic",
        "emoji-food-symbolic",
    ] {
        assert_eq!(shown(&[name], 16), name);
    }
    assert_eq!(
        shown(&["preferences-system-time-symbolic"], 16),
        "emoji-recent-symbolic"
    );
    for name in ["web-browser-symbolic", "internet-web-browser-symbolic"] {
        assert_eq!(shown(&[name], 16), "folder-remote-symbolic");
    }
}

#[test]
fn meridians_theme_has_drawings_of_its_own_for_16_and_24_pixels_at_any_scale() {
    let Some(icons) = workspace_icons() else {
        return;
    };
    let theme = IconTheme::load_in(vec![icons], "Meridian");
    let folder = |name, size, scale| {
        let (_, file) = theme.find_first(&[name], size, scale).unwrap();
        let folder = file.parent().unwrap();
        let size_folder = folder.parent().unwrap().file_name().unwrap();
        format!(
            "{}/{}",
            size_folder.to_string_lossy(),
            folder.file_name().unwrap().to_string_lossy()
        )
    };
    for (name, context) in [
        ("folder", "places"),
        ("x-office-document", "mimetypes"),
        ("computer", "devices"),
    ] {
        assert_eq!(folder(name, 16, 1), format!("16x16/{context}"));
        assert_eq!(folder(name, 24, 1), format!("24x24/{context}"));
        assert_eq!(folder(name, 32, 1), format!("scalable/{context}"));
        // Small icons keep their own drawing at 2x and 3x, drawn larger
        // instead of switching to the 24 px or scalable drawing.
        assert_eq!(folder(name, 16, 2), format!("16x16@2/{context}"));
        assert_eq!(folder(name, 24, 2), format!("24x24@2/{context}"));
        assert_eq!(folder(name, 16, 3), format!("16x16@3/{context}"));
        assert_eq!(folder(name, 24, 3), format!("24x24@3/{context}"));
    }
}

#[test]
fn meridians_symbolic_icons_are_drawn_on_the_24_grid_from_24_pixels() {
    let Some(icons) = workspace_icons() else {
        return;
    };
    let theme = IconTheme::load_in(vec![icons], "Meridian");
    let folder = |size, scale| {
        let (_, file) = theme.find_first(&["folder-symbolic"], size, scale).unwrap();
        let folder = file.parent().unwrap().parent().unwrap();
        folder.file_name().unwrap().to_string_lossy().into_owned()
    };
    assert_eq!(folder(16, 1), "symbolic");
    assert_eq!(folder(23, 1), "symbolic");
    assert_eq!(folder(16, 2), "symbolic@2");
    assert_eq!(folder(16, 3), "symbolic@3");
    assert_eq!(folder(24, 1), "symbolic-24");
    assert_eq!(folder(32, 1), "symbolic-24");
    assert_eq!(folder(24, 2), "symbolic-24@2");
    assert_eq!(folder(64, 2), "symbolic-24@2");
    assert_eq!(folder(24, 3), "symbolic-24@3");
    assert_eq!(folder(64, 3), "symbolic-24@3");
}

#[test]
fn directories_for_rejects_parent_and_absolute_paths_in_index_theme() {
    let dir = tempfile::tempdir().expect("tempdir");
    let outside = dir.path().join("outside");
    let theme_root = dir.path().join("icons/Evil");
    std::fs::create_dir_all(&outside).expect("outside dir");
    std::fs::create_dir_all(&theme_root).expect("theme root");
    std::fs::write(outside.join("escaped.svg"), "<svg/>").expect("write outside icon");

    let index = format!(
        "[Icon Theme]\nName=Evil\nDirectories=../../outside,{abs}\n\n\
         [../../outside]\nSize=16\nType=Fixed\n\n\
         [{abs}]\nSize=16\nType=Fixed\n",
        abs = outside.display(),
    );
    std::fs::write(theme_root.join("index.theme"), index).expect("write index.theme");

    let theme = IconTheme::load_in(vec![dir.path().join("icons")], "Evil");
    assert_eq!(
        theme.find("escaped", 16, 1),
        None,
        "path traversal entries in index.theme must not escape the theme root"
    );
}

#[test]
fn index_theme_rejects_fifo_and_oversized_files() {
    let dir = tempfile::tempdir().expect("tempdir");

    let fifo_root = dir.path().join("primary/FifoTheme");
    let fallback_root = dir.path().join("fallback/FifoTheme");
    std::fs::create_dir_all(&fifo_root).expect("fifo root");
    std::fs::create_dir_all(fallback_root.join("a")).expect("fallback dir");
    let fifo = fifo_root.join("index.theme");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .expect("mkfifo");
    std::fs::write(
        fallback_root.join("index.theme"),
        "[Icon Theme]\nName=FifoTheme\nDirectories=a\n[a]\nSize=16\n",
    )
    .expect("fallback index");
    std::fs::write(fallback_root.join("a/ok.svg"), "<svg/>").expect("ok icon");

    let bases = vec![dir.path().join("primary"), dir.path().join("fallback")];
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let theme = IconTheme::load_in(bases, "FifoTheme");
        let _ = tx.send(theme.find("ok", 16, 1));
    });
    let fifo_result = rx.recv_timeout(std::time::Duration::from_millis(250));
    if fifo_result.is_err() {
        let _ = std::fs::OpenOptions::new().write(true).open(&fifo);
        let _ = worker.join();
        panic!("index.theme FIFO must not block");
    }
    worker.join().expect("worker");
    assert_eq!(
        fifo_result.expect("channel"),
        Some(fallback_root.join("a/ok.svg")),
        "FIFO index.theme must be skipped so fallback theme root loads"
    );

    let big_root = dir.path().join("big/BigTheme");
    std::fs::create_dir_all(big_root.join("a")).expect("big dir");
    std::fs::write(big_root.join("a/huge.svg"), "<svg/>").expect("huge icon");
    let mut big_index = String::from("[Icon Theme]\nName=BigTheme\nDirectories=a\n[a]\nSize=16\n#");
    big_index.push_str(&"x".repeat(2 * 1024 * 1024));
    std::fs::write(big_root.join("index.theme"), big_index).expect("big index");
    let big_theme = IconTheme::load_in(vec![dir.path().join("big")], "BigTheme");
    assert_eq!(
        big_theme.find("huge", 16, 1),
        None,
        "index.theme past 2 MiB cap must be rejected"
    );
}

#[test]
fn in_folder_and_theme_loading_reject_path_traversal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let outside = dir.path().join("outside");
    let folder = dir.path().join("icons/tray");
    let icons_base = dir.path().join("icons/themes");
    let child_root = icons_base.join("Child");
    let escaped_theme = dir.path().join("escaped-theme");

    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&child_root).unwrap();
    std::fs::create_dir_all(escaped_theme.join("a")).unwrap();
    std::fs::write(outside.join("secret.png"), "png").unwrap();
    std::fs::write(outside.join("secret.svg"), "<svg/>").unwrap();
    std::fs::write(
        escaped_theme.join("index.theme"),
        "[Icon Theme]\nName=Escaped\nDirectories=a\n[a]\nSize=16\n",
    )
    .unwrap();
    std::fs::write(escaped_theme.join("a/leaked.svg"), "<svg/>").unwrap();

    // `in_folder` must reject relative traversal and absolute icon paths.
    let abs_icon = outside.join("secret");
    assert_eq!(in_folder(&folder, "../../outside/secret", 16, 1), None);
    assert_eq!(
        in_folder(&folder, abs_icon.to_str().expect("utf8 path"), 16, 1),
        None
    );

    // `IconTheme::load_in` must reject traversal or absolute theme names.
    assert_eq!(
        IconTheme::load_in(vec![icons_base.clone()], "../../escaped-theme").find("leaked", 16, 1),
        None
    );
    assert_eq!(
        IconTheme::load_in(
            vec![icons_base.clone()],
            escaped_theme.to_str().expect("utf8 path"),
        )
        .find("leaked", 16, 1),
        None
    );

    // `Inherits=` must reject relative traversal and absolute theme paths.
    std::fs::write(
        child_root.join("index.theme"),
        format!(
            "[Icon Theme]\nName=Child\nInherits=../../escaped-theme,{}\nDirectories=\n",
            escaped_theme.display()
        ),
    )
    .unwrap();
    let child = IconTheme::load_in(vec![icons_base], "Child");
    assert_eq!(child.find("leaked", 16, 1), None);
}

static REVISION_LOCK: Mutex<()> = Mutex::new(());

struct RegisteredBaseDir(PathBuf);

impl RegisteredBaseDir {
    fn new(path: &Path) -> Self {
        register_base_dir(path);
        Self(path.to_path_buf())
    }
}

impl Drop for RegisteredBaseDir {
    fn drop(&mut self) {
        unregister_base_dir(&self.0);
    }
}

#[test]
fn register_base_dir_resolves_icons_and_invalidates_cache() {
    let _guard = REVISION_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let icon = dir.path().join("registered-test-icon-symbolic.svg");
    std::fs::write(&icon, "<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
    let before = IconTheme::revision();
    let _registered = RegisteredBaseDir::new(dir.path());
    assert!(IconTheme::revision() > before);
    let theme = IconTheme::cached("hicolor");
    assert_eq!(
        theme.find("registered-test-icon-symbolic", 16, 1),
        Some(icon)
    );
}
